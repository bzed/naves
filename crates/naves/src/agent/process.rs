// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Ending an agent program together with what it started. Agent programs are often wrappers (`npx` starts `node`
//! which starts the CLI), so killing only the direct child leaves the rest running. On Unix the program leads a
//! process group of its own and the whole group gets SIGKILL through `kill(1)`: the standard library only kills the
//! direct child, and `unsafe` (for `killpg`) is forbidden. Elsewhere only the direct child is killed by the callers:
//! a program it started and that outlives it stays.

use std::process::Command;

/// Makes the program that `command` starts the leader of a process group of its own, so that [`kill_group`] can end
/// it together with what it started. Does nothing outside Unix.
pub(crate) fn lead_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// Sends SIGKILL to the process group that `leader` leads (see [`lead_group`]). Returns whether it was sent; `false`
/// also outside Unix, where the caller kills the direct child itself.
pub(crate) fn kill_group(leader: u32) -> bool {
    #[cfg(unix)]
    {
        use std::process::Stdio;
        let group = format!("-{leader}");
        Command::new("kill")
            .args(["-KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(unix))]
    {
        let _ = leader;
        false
    }
}
