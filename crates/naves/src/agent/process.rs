// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Ending an agent program together with what it started. Agent programs are often wrappers (`npx` starts `node`
//! which starts the CLI), so killing only the direct child leaves the rest running. On Unix the program leads a
//! process group of its own and the whole group gets SIGKILL through `kill(1)`: the standard library only kills the
//! direct child, and `unsafe` (for `killpg`) is forbidden. On Windows `taskkill /T /F` ends the child and every
//! program below it. Elsewhere only the direct child is killed by the callers: a program it started and that
//! outlives it stays.

use std::ffi::OsString;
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

/// The program and its arguments that end the program `leader` and everything it started: `kill -KILL` on the
/// group that `leader` leads on Unix (see [`lead_group`]), `taskkill` on the tree below it on Windows. A separate
/// function, so that each platform's words are tested without a process.
#[cfg(any(unix, windows))]
pub(crate) fn kill_command(leader: u32) -> (OsString, Vec<OsString>) {
    #[cfg(unix)]
    {
        (
            OsString::from("kill"),
            vec![
                OsString::from("-KILL"),
                OsString::from("--"),
                OsString::from(format!("-{leader}")),
            ],
        )
    }
    #[cfg(windows)]
    {
        (
            OsString::from("taskkill"),
            vec![
                OsString::from("/T"),
                OsString::from("/F"),
                OsString::from("/PID"),
                OsString::from(leader.to_string()),
            ],
        )
    }
}

/// Ends the program `leader` and everything it started with [`kill_command`], without a shell. Returns whether the
/// program ran and exited with success; `false` also on a platform without such a program, where the caller kills
/// the direct child itself.
pub(crate) fn kill_group(leader: u32) -> bool {
    #[cfg(any(unix, windows))]
    {
        use std::process::Stdio;
        let (program, args) = kill_command(leader);
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = leader;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of a command, for comparing.
    fn words(command: (OsString, Vec<OsString>)) -> (String, Vec<String>) {
        let (program, args) = command;
        (
            program.to_string_lossy().into_owned(),
            args.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
        )
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn kill_command_names_the_tree() {
        let (program, args) = words(kill_command(42));
        #[cfg(unix)]
        assert_eq!(
            (program.as_str(), args),
            ("kill", ["-KILL", "--", "-42"].map(String::from).to_vec())
        );
        #[cfg(windows)]
        assert_eq!(
            (program.as_str(), args),
            (
                "taskkill",
                ["/T", "/F", "/PID", "42"].map(String::from).to_vec()
            )
        );
    }
}
