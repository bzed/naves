// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Adding `naves mcp --attach` to an agent CLI's own MCP settings, by running the CLI's own `mcp add` command.
//! Náves never writes another program's configuration file.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// An agent CLI that Náves knows how to register with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentCli {
    /// A short stable id.
    pub id: &'static str,
    /// The name shown to people.
    pub name: &'static str,
    /// The program looked up on `PATH`.
    pub program: &'static str,
}

/// The agent CLIs, in the order they are shown.
pub const CLIS: [AgentCli; 5] = [
    AgentCli {
        id: "claude",
        name: "Claude Code",
        program: "claude",
    },
    AgentCli {
        id: "codex",
        name: "Codex",
        program: "codex",
    },
    AgentCli {
        id: "gemini",
        name: "Gemini CLI",
        program: "gemini",
    },
    AgentCli {
        id: "vibe",
        name: "Mistral Vibe",
        program: "vibe",
    },
    AgentCli {
        id: "opencode",
        name: "OpenCode",
        program: "opencode",
    },
];

/// How long each command may run.
const DEADLINE: Duration = Duration::from_secs(30);
/// How long to wait for the end of a command's standard error after the command ended.
const STDERR_GRACE: Duration = Duration::from_secs(2);
/// How much of a command's standard error is kept.
const STDERR_KEEP: usize = 64 * 1024;

/// Where the CLI is: a lookup in the `PATH` given (`None` finds nothing).
#[must_use]
pub fn find_in(cli: &AgentCli, path: Option<&OsStr>) -> Option<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_default();
    which::which_in(cli.program, path, cwd).ok()
}

/// What the agent runs: `naves` when the given `PATH` resolves it to this program, else this program's full path.
#[must_use]
pub fn naves_command_in(path: Option<&OsStr>) -> PathBuf {
    let Ok(exe) = std::env::current_exe() else {
        return PathBuf::from("naves");
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    let same = which::which_in("naves", path, cwd)
        .ok()
        .and_then(|found| Some((found.canonicalize().ok()?, exe.canonicalize().ok()?)))
        .is_some_and(|(a, b)| a == b);
    if same { PathBuf::from("naves") } else { exe }
}

fn words(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

/// `head`, then `naves`, then `tail`.
fn around(head: &[&str], naves: &Path, tail: &[&str]) -> Vec<OsString> {
    let mut v = words(head);
    v.push(naves.as_os_str().to_owned());
    v.extend(words(tail));
    v
}

/// The commands to run in order, each with the program name first. The last one adds the entry and must succeed;
/// the ones before it remove an older entry and may fail (there may be none).
#[must_use]
pub fn commands(cli: &AgentCli, naves: &Path) -> Vec<Vec<OsString>> {
    let run = ["mcp", "--attach"];
    match cli.id {
        "claude" => vec![
            words(&["claude", "mcp", "remove", "--scope", "user", "naves"]),
            around(
                &["claude", "mcp", "add", "--scope", "user", "naves", "--"],
                naves,
                &run,
            ),
        ],
        "codex" => vec![
            words(&["codex", "mcp", "remove", "naves"]),
            around(&["codex", "mcp", "add", "naves", "--"], naves, &run),
        ],
        "gemini" => vec![
            words(&["gemini", "mcp", "remove", "--scope", "user", "naves"]),
            around(
                &["gemini", "mcp", "add", "--scope", "user", "naves"],
                naves,
                &run,
            ),
        ],
        "vibe" => vec![
            words(&["vibe", "mcp", "remove", "naves"]),
            around(
                &[
                    "vibe",
                    "mcp",
                    "add",
                    "naves",
                    "--transport",
                    "stdio",
                    "--command",
                ],
                naves,
                &["--arg", "mcp", "--arg", "--attach"],
            ),
        ],
        // `opencode mcp add` writes the entry anew, and there is no `remove`
        "opencode" => vec![around(
            &["opencode", "mcp", "add", "--global", "naves", "--"],
            naves,
            &run,
        )],
        _ => Vec::new(),
    }
}

/// Runs the commands of `cli` with the program found at `program`; each gets 30 s.
///
/// # Errors
///
/// Why the entry could not be added: the exit code and the last line of the program's standard error, or that it
/// did not answer in time.
pub fn add(cli: &AgentCli, program: &Path, naves: &Path) -> Result<(), String> {
    add_within(cli, program, naves, DEADLINE)
}

/// [`add`] with a deadline of its own, for tests.
fn add_within(
    cli: &AgentCli,
    program: &Path,
    naves: &Path,
    deadline: Duration,
) -> Result<(), String> {
    let all = commands(cli, naves);
    let last = all.len().saturating_sub(1);
    for (i, command) in all.iter().enumerate() {
        let args = command.get(1..).unwrap_or_default();
        let result = run(cli.program, program, args, deadline);
        if i == last {
            result?;
        } else if let Err(reason) = result {
            // the old entry may not exist; the add that follows says what really is wrong
            tracing::debug!("{} remove step: {reason}", cli.program);
        }
    }
    Ok(())
}

/// The last 64 KiB of what a pipe delivers; the pipe is read to its end so that the child never blocks on it.
fn keep_tail(mut pipe: impl Read, tail: &Mutex<Vec<u8>>) {
    let mut chunk = [0u8; 4096];
    while let Ok(n) = pipe.read(&mut chunk) {
        if n == 0 {
            break;
        }
        let Ok(mut kept) = tail.lock() else { break };
        kept.extend_from_slice(chunk.get(..n).unwrap_or_default());
        if kept.len() > STDERR_KEEP {
            let cut = kept.len() - STDERR_KEEP;
            kept.drain(..cut);
        }
    }
}

/// Stops the command and whatever it started. On Unix the command leads a process group of its own (see `run`),
/// and the whole group gets SIGKILL through `kill(1)`: the standard library only kills the direct child, and
/// `unsafe` (for `killpg`) is forbidden. Elsewhere only the direct child is killed: a program it started and that
/// outlives it stays.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let sent = Command::new("kill")
            .args(["-KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if sent.is_ok_and(|s| s.success()) {
            let _ = child.wait();
            return;
        }
    }
    // killed and reaped; failures mean the process is already gone, which is what we want
    let _ = child.kill();
    let _ = child.wait();
}

fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}

/// Runs one command without a shell and without input; `name` is how the program is called in messages.
fn run(name: &str, program: &Path, args: &[OsString], deadline: Duration) -> Result<(), String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // its own process group, so that `stop` can end the command together with what it started
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot start {name}: {e}"))?;
    let tail = Arc::new(Mutex::new(Vec::new()));
    let (done, ended) = mpsc::channel();
    if let Some(pipe) = child.stderr.take() {
        let tail = Arc::clone(&tail);
        std::thread::spawn(move || {
            keep_tail(pipe, &tail);
            // the receiver is gone when the command was given up; nobody needs the signal then
            let _ = done.send(());
        });
    }
    let end = Instant::now() + deadline;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => {
                // std has no wait with a timeout; this runs on the blocking pool, never on the GUI thread
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                stop(&mut child);
                return Err(format!(
                    "{name} did not answer within {} s",
                    deadline.as_secs().max(1)
                ));
            }
            Err(e) => return Err(format!("Cannot wait for {name}: {e}")),
        }
    };
    if status.success() {
        return Ok(());
    }
    // A program the command started may hold the pipe open after the command ended: wait for its end only a
    // moment, then take what was read so far.
    let _ = ended.recv_timeout(STDERR_GRACE);
    let stderr = tail.lock().map(|kept| kept.clone()).unwrap_or_default();
    let why = last_line(&stderr);
    let head = status.code().map_or_else(
        || format!("{name} was stopped by a signal"),
        |n| format!("{name} stopped with code {n}"),
    );
    Err(if why.is_empty() {
        head
    } else {
        format!("{head}: {why}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(parts: &[&str]) -> Vec<OsString> {
        parts.iter().map(OsString::from).collect()
    }

    fn cli(id: &str) -> AgentCli {
        *CLIS.iter().find(|c| c.id == id).unwrap()
    }

    #[test]
    fn each_cli_gets_its_commands() {
        let n = Path::new("/x/naves");
        let table: [(&str, Vec<Vec<OsString>>); 5] = [
            (
                "claude",
                vec![
                    os(&["claude", "mcp", "remove", "--scope", "user", "naves"]),
                    os(&[
                        "claude", "mcp", "add", "--scope", "user", "naves", "--", "/x/naves",
                        "mcp", "--attach",
                    ]),
                ],
            ),
            (
                "codex",
                vec![
                    os(&["codex", "mcp", "remove", "naves"]),
                    os(&[
                        "codex", "mcp", "add", "naves", "--", "/x/naves", "mcp", "--attach",
                    ]),
                ],
            ),
            (
                "gemini",
                vec![
                    os(&["gemini", "mcp", "remove", "--scope", "user", "naves"]),
                    os(&[
                        "gemini", "mcp", "add", "--scope", "user", "naves", "/x/naves", "mcp",
                        "--attach",
                    ]),
                ],
            ),
            (
                "vibe",
                vec![
                    os(&["vibe", "mcp", "remove", "naves"]),
                    os(&[
                        "vibe",
                        "mcp",
                        "add",
                        "naves",
                        "--transport",
                        "stdio",
                        "--command",
                        "/x/naves",
                        "--arg",
                        "mcp",
                        "--arg",
                        "--attach",
                    ]),
                ],
            ),
            (
                "opencode",
                vec![os(&[
                    "opencode", "mcp", "add", "--global", "naves", "--", "/x/naves", "mcp",
                    "--attach",
                ])],
            ),
        ];
        assert_eq!(
            CLIS.map(|c| c.id),
            ["claude", "codex", "gemini", "vibe", "opencode"]
        );
        for (id, want) in table {
            assert_eq!(commands(&cli(id), n), want, "{id}");
        }
    }

    #[test]
    fn a_lookup_needs_the_program_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        assert!(find_in(&cli("claude"), Some(dir.path().as_os_str())).is_none());
        assert!(find_in(&cli("claude"), None).is_none());
        #[cfg(unix)]
        {
            let fake = fake_cli(dir.path(), "claude", 0, "");
            assert_eq!(
                find_in(&cli("claude"), Some(dir.path().as_os_str())),
                Some(fake)
            );
        }
    }

    #[test]
    fn naves_is_called_by_its_full_path_when_the_path_does_not_have_it() {
        let dir = tempfile::tempdir().unwrap();
        let got = naves_command_in(Some(dir.path().as_os_str()));
        assert_eq!(got, std::env::current_exe().unwrap());
    }

    /// A fake CLI that appends its arguments to `args.log`, writes `stderr` and exits with `code`.
    #[cfg(unix)]
    fn fake_cli(dir: &Path, name: &str, code: i32, stderr: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        let log = dir.join("args.log");
        let script = format!(
            "#!/bin/sh\n[ -n \"$FAKE_PROBE\" ] && exit 0\n\
             for a in \"$@\"; do printf '%s ' \"$a\"; done >> '{}'\necho >> '{}'\n\
             echo '{stderr}' >&2\nexit {code}\n",
            log.display(),
            log.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready(&path);
        path
    }

    /// Waits until the script can be executed: while another thread forks, a script that was just written can
    /// still be open for writing in the child, and `exec` then fails with "text file busy". The scripts end at
    /// once when `FAKE_PROBE` is set.
    #[cfg(unix)]
    fn ready(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let probe = Command::new(path)
                .env("FAKE_PROBE", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match probe {
                Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                other => break assert!(other.unwrap().success()),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn add_runs_remove_then_add() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_cli(dir.path(), "claude", 0, "");
        add(&cli("claude"), &fake, Path::new("naves")).unwrap();
        let log = std::fs::read_to_string(dir.path().join("args.log")).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(
            lines,
            [
                "mcp remove --scope user naves ",
                "mcp add --scope user naves -- naves mcp --attach "
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_remove_does_not_stop_the_add() {
        // the fake fails every call; the add's own failure is the one reported
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_cli(dir.path(), "claude", 3, "boom");
        let e = add(&cli("claude"), &fake, Path::new("naves")).unwrap_err();
        assert_eq!(e, "claude stopped with code 3: boom");
        let log = std::fs::read_to_string(dir.path().join("args.log")).unwrap();
        assert_eq!(log.lines().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_add_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let fake = fake_cli(dir.path(), "claude", 1, "first\nboom");
        assert_eq!(
            add(&cli("claude"), &fake, Path::new("naves")),
            Err("claude stopped with code 1: boom".to_string())
        );
    }

    #[cfg(unix)]
    fn mkfifo(path: &Path) {
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap();
        assert!(made.success());
    }

    #[cfg(unix)]
    fn script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            path,
            format!("#!/bin/sh\n[ -n \"$FAKE_PROBE\" ] && exit 0\n{body}"),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready(path);
    }

    /// Whether the process exists (a zombie that nobody has reaped yet counts, so callers poll).
    #[cfg(unix)]
    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[cfg(unix)]
    #[test]
    fn a_hanging_add_is_stopped_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("fifo");
        mkfifo(&fifo);
        let pids = dir.path().join("pids");
        let fake = dir.path().join("claude");
        // a helper that holds the fifo, then the script itself: `read` blocks until something writes to the fifo,
        // which nothing does
        script(
            &fake,
            &format!(
                "(read y < '{f}') &\necho $! >> '{p}'\necho $$ >> '{p}'\nread x < '{f}'\n",
                f = fifo.display(),
                p = pids.display()
            ),
        );
        let e = add_within(
            &cli("claude"),
            &fake,
            Path::new("naves"),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert_eq!(e, "claude did not answer within 1 s");
        let pids = std::fs::read_to_string(&pids).unwrap();
        assert_eq!(pids.split_whitespace().count(), 4, "two commands ran");
        let deadline = Instant::now() + Duration::from_secs(30);
        for pid in pids.split_whitespace() {
            while alive(pid) {
                assert!(Instant::now() < deadline, "process {pid} was not killed");
                std::thread::yield_now();
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_left_holding_stderr_does_not_hold_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("fifo");
        mkfifo(&fifo);
        let fake = dir.path().join("claude");
        // the command fails at once, but a program it started keeps its standard error open until released
        script(
            &fake,
            &format!("(read y < '{}') &\necho boom >&2\nexit 1\n", fifo.display()),
        );
        let start = Instant::now();
        let e = add(&cli("claude"), &fake, Path::new("naves")).unwrap_err();
        assert_eq!(e, "claude stopped with code 1: boom");
        assert!(start.elapsed() < Duration::from_secs(20));
        // release the helpers: readers that wait to open a fifo are all let go by the first writer
        std::fs::write(&fifo, "go\n").unwrap();
    }

    #[test]
    fn a_program_that_cannot_start_is_named() {
        let e = add(
            &cli("claude"),
            Path::new("/nonexistent/claude"),
            Path::new("naves"),
        )
        .unwrap_err();
        assert!(e.starts_with("Cannot start claude: "), "{e}");
    }
}
