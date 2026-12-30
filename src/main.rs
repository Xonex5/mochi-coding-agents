//! Coding agents: what each Claude Code session is doing, on the island.
//! T3 Code runs Claude Code, so its sessions show too.
//!
//! One program, two jobs. mochid starts it as the plugin's backend, which
//! gives Claude Code its hooks (`claude.rs`), keeps the sessions and shows
//! them (`island.rs`). The hooks run it as `coding-agents hook`, which tells
//! the backend what a session is doing (`hook.rs`).

mod claude;
mod hook;
mod island;
mod process;
mod sessions;

use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|word| word == "hook")
    {
        hook::hook();
        return ExitCode::SUCCESS;
    }
    mochi_sdk::run(island::run)
}
