// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Starting `DayZDiag` as a navmesh data server: the server tree in the sandbox, the mod link in the
//! install, the readiness probe and the stop. `DayZDiag` and Proton are fakes ([`FakeEnv`]); nothing here
//! touches a real install, and every run lives under a temporary directory.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code; failing loudly is the point"
)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use naves_export::navmesh::NavmeshError;
use naves_export::navmesh_server::{DataServer, ServerOptions};
use naves_export::testing::FakeEnv;
use tempfile::TempDir;

/// The world name of the test project.
const WORLD: &str = "naves_test";

/// A fake tool set, a built test project and the temporary folder both live in.
struct Setup {
    root: TempDir,
    env: FakeEnv,
    project: TempDir,
}

impl Setup {
    /// The DayZ install of the fake Steam folder.
    fn dayz(&self) -> PathBuf {
        self.root.path().join("steam/steamapps/common/DayZ")
    }

    /// The mod of the test project.
    fn mod_dir(&self) -> PathBuf {
        self.project
            .path()
            .join("build")
            .join(format!("@naves_{WORLD}"))
    }

    /// Where the server links the mod to.
    fn link(&self) -> PathBuf {
        self.dayz().join(format!("@naves_{WORLD}"))
    }

    /// Where the sandboxes are created.
    fn sandboxes(&self) -> PathBuf {
        self.root.path().join("sandboxes")
    }

    /// How many sandboxes are left.
    fn sandbox_count(&self) -> usize {
        std::fs::read_dir(self.sandboxes()).map_or(0, std::iter::Iterator::count)
    }
}

/// A fake tool set plus a project that `naves build` already built.
fn setup() -> Setup {
    let root = TempDir::new().unwrap();
    let env = FakeEnv::new(root.path()).unwrap();
    let project = TempDir::new().unwrap();
    let setup = Setup { root, env, project };
    let addons = setup.mod_dir().join("addons");
    std::fs::create_dir_all(&addons).unwrap();
    std::fs::write(addons.join("x.pbo"), b"PBO\0").unwrap();
    let mission = setup
        .project
        .path()
        .join("build/missions")
        .join(format!("dayzOffline.{WORLD}"));
    std::fs::create_dir_all(mission.join("db")).unwrap();
    std::fs::write(mission.join("init.c"), "void main() { BuildAnywhere(); }\n").unwrap();
    std::fs::write(mission.join("db/types.xml"), "<types/>\n").unwrap();
    setup
}

/// Server options with a data port that no other test uses.
fn options() -> ServerOptions {
    ServerOptions {
        data_port: free_port(),
        ..ServerOptions::default()
    }
}

/// How many times a start is tried on a fresh port.
///
/// `free_port` binds `127.0.0.1:0`, reads the number and drops the listener again, so until the start checks
/// it, another test of this binary can be given the same ephemeral port — as the local port of a client
/// connection. Only the "port … is in use" failure of a start comes from that, so only it is repeated, always
/// with a fresh port; every other failure is the test's own.
const PORT_ATTEMPTS: u32 = 5;

/// A free TCP port on `127.0.0.1`: bind port 0, read the number, drop it. The tests never use the real
/// 36533, so a running DayZ cannot make them fail.
fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

/// [`DataServer::start`] for `project_dir` with `base`, on a port that no other test holds (see
/// [`PORT_ATTEMPTS`]).
fn start_on_a_free_port(
    setup: &Setup,
    project_dir: &Path,
    base: &ServerOptions,
) -> Result<DataServer, NavmeshError> {
    for attempt in 1..=PORT_ATTEMPTS {
        let opts = ServerOptions {
            data_port: free_port(),
            ..base.clone()
        };
        let started = DataServer::start(&setup.env.tools(), project_dir, WORLD, &opts);
        let taken =
            matches!(&started, Err(NavmeshError::Start(message)) if message.contains("is in use"));
        if taken && attempt < PORT_ATTEMPTS {
            continue;
        }
        return started;
    }
    panic!("no data port was free after {PORT_ATTEMPTS} attempts");
}

/// A server that has to start: `base` are the options of the test, without its data port.
fn start_server(setup: &Setup, project_dir: &Path, base: &ServerOptions) -> DataServer {
    match start_on_a_free_port(setup, project_dir, base) {
        Ok(server) => server,
        Err(error) => panic!("the data server did not start: {error}"),
    }
}

/// The message of a [`DataServer::start`] that has to fail: a port another test took is not the failure under
/// test, so it is repeated with a fresh port like in [`start_server`].
fn start_failure(setup: &Setup, project_dir: &Path, base: &ServerOptions) -> String {
    match start_on_a_free_port(setup, project_dir, base) {
        Ok(server) => {
            drop(server);
            panic!("the start should have failed");
        }
        Err(NavmeshError::Start(message)) => message,
        Err(other) => panic!("expected NavmeshError::Start, got {other}"),
    }
}

/// Polls `done` until it is true, with a deadline; no fixed sleeps to wait for state.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

/// The lines of the fake Proton's log of the `DayZDiag` call, once the fake wrote it.
fn diag_calls(setup: &Setup) -> String {
    let path = setup.root.path().join("diag-calls.log");
    wait_until("the fake Proton to log the DayZDiag call", || path.exists());
    std::fs::read_to_string(path).unwrap()
}

/// The argument of `-name=value` in the fake Proton's log.
fn argument<'a>(calls: &'a str, name: &str) -> &'a str {
    let prefix = format!("-{name}=");
    calls
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {prefix} in the call: {calls}"))
}

/// Whether `/proc/<pid>` still exists: a picked up zombie is gone, a running process is not.
fn running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Whether the process still runs: a zombie has finished, even though `/proc/<pid>` stays until its parent
/// reaps it, and only the `DataServer` can reap.
fn alive(pid: u32) -> bool {
    let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
        return false;
    };
    !status
        .lines()
        .filter_map(|line| line.strip_prefix("State:"))
        .any(|state| state.trim_start().starts_with('Z'))
}

/// The PID of the fake `DayZDiag`, read from the pid file the fake Proton writes.
fn diag_pid(server: &DataServer) -> u32 {
    let path = server.sandbox().join("prefix/fake-diag.pid");
    let mut pid = None;
    wait_until("the fake DayZDiag to write its pid file", || {
        if let Ok(text) = std::fs::read_to_string(&path) {
            pid = text.trim().parse::<u32>().ok();
        }
        pid.is_some()
    });
    pid.unwrap()
}

/// The single `Start` message of a failed [`DataServer::start`].
fn start_error(result: Result<DataServer, NavmeshError>) -> String {
    match result {
        Err(NavmeshError::Start(message)) => message,
        Err(other) => panic!("expected NavmeshError::Start, got {other}"),
        Ok(_) => panic!("the start should have failed"),
    }
}

#[test]
fn start_links_the_mod_and_writes_the_server_tree() {
    let setup = setup();
    let server = start_server(&setup, setup.project.path(), &options());

    let link = setup.link();
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "{} should be a symlink",
        link.display()
    );
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        setup.mod_dir().canonicalize().unwrap()
    );

    let sandbox = server.sandbox().to_path_buf();
    assert!(sandbox.starts_with(setup.sandboxes()));
    let config = std::fs::read_to_string(sandbox.join("serverDZ_navmesh.cfg")).unwrap();
    for line in [
        "verifySignatures = 0;",
        "BattlEye = 0;",
        "maxPlayers = 10;",
        "instanceId = 1;",
        &format!("template=\"dayzOffline.{WORLD}\";"),
    ] {
        assert!(config.contains(line), "the config has no {line}: {config}");
    }

    let mission = sandbox
        .join("mpmissions")
        .join(format!("dayzOffline.{WORLD}"));
    assert_eq!(
        std::fs::read_to_string(mission.join("init.c")).unwrap(),
        "void main()\n{\n}\n"
    );
    assert_eq!(
        std::fs::read_to_string(mission.join("db/types.xml")).unwrap(),
        "<types/>\n",
        "the mission is a full copy, not only init.c"
    );

    let calls = diag_calls(&setup);
    for expected in [
        "./DayZDiag_x64.exe",
        "-server",
        "-startNavmeshDataServer",
        &format!("-mod=@naves_{WORLD}"),
    ] {
        assert!(
            calls.lines().any(|line| line == expected),
            "no {expected} in the call: {calls}"
        );
    }
    assert!(
        argument(&calls, "config").starts_with("Z:\\"),
        "the config path must be a Z: path: {calls}"
    );
    assert!(argument(&calls, "config").ends_with("serverDZ_navmesh.cfg"));
    assert!(argument(&calls, "mission").ends_with(&format!("dayzOffline.{WORLD}")));
    assert!(argument(&calls, "profiles").ends_with("profiles"));
    assert_ne!(argument(&calls, "port"), "2302", "no default ports");

    let data_path = calls
        .lines()
        .find_map(|line| line.strip_prefix("STEAM_COMPAT_DATA_PATH="))
        .unwrap();
    assert!(
        Path::new(data_path).starts_with(&sandbox),
        "the private prefix must be in the sandbox: {data_path}"
    );
    assert!(
        !calls.contains("compatdata/221100"),
        "never the game's prefix"
    );

    server.stop().unwrap();
}

#[test]
fn stop_removes_the_link_the_sandbox_and_the_process() {
    let setup = setup();
    let server = start_server(&setup, setup.project.path(), &options());
    let pid = diag_pid(&server);
    assert!(running(pid), "the fake server runs");
    let sandbox = server.sandbox().to_path_buf();

    server.stop().unwrap();

    assert!(!setup.link().exists(), "the mod link is gone");
    assert!(!sandbox.exists(), "the sandbox is gone");
    wait_until("the fake DayZDiag to exit", || !running(pid));
}

#[test]
fn drop_cleans_up_too() {
    let setup = setup();
    let server = start_server(&setup, setup.project.path(), &options());
    let pid = diag_pid(&server);
    let sandbox = server.sandbox().to_path_buf();

    drop(server);

    assert!(!setup.link().exists(), "the mod link is gone");
    assert!(!sandbox.exists(), "the sandbox is gone");
    wait_until("the fake DayZDiag to exit", || !running(pid));
}

#[test]
fn a_stale_link_to_this_mod_is_reused() {
    let setup = setup();
    std::os::unix::fs::symlink(setup.mod_dir(), setup.link()).unwrap();

    let server = start_server(&setup, setup.project.path(), &options());
    assert_eq!(
        std::fs::read_link(setup.link()).unwrap(),
        setup.mod_dir().canonicalize().unwrap()
    );
    server.stop().unwrap();
    assert!(!setup.link().exists(), "the stale link goes with the run");
}

#[test]
fn a_foreign_entry_is_never_touched() {
    for case in ["folder", "file", "symlink"] {
        let setup = setup();
        let elsewhere = setup.root.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let link = setup.link();
        match case {
            "folder" => std::fs::create_dir_all(&link).unwrap(),
            "file" => std::fs::write(&link, b"not a link\n").unwrap(),
            _ => std::os::unix::fs::symlink(&elsewhere, &link).unwrap(),
        }
        let message = start_failure(&setup, setup.project.path(), &options());

        assert!(
            message.contains(&link.display().to_string()),
            "the error names the path: {message}"
        );
        let entry = std::fs::symlink_metadata(&link).unwrap();
        match case {
            "folder" => assert!(entry.is_dir(), "{case} is unchanged"),
            "file" => assert!(entry.is_file(), "{case} is unchanged"),
            _ => {
                assert!(entry.file_type().is_symlink());
                assert_eq!(std::fs::read_link(&link).unwrap(), elsewhere);
            }
        }
        assert!(
            !setup.root.path().join("diag-calls.log").exists(),
            "nothing was started ({case})"
        );
        assert_eq!(setup.sandbox_count(), 0, "no sandbox is left ({case})");
    }
}

#[test]
fn stop_leaves_a_foreign_link_alone() {
    let setup = setup();
    let server = start_server(&setup, setup.project.path(), &options());
    let elsewhere = setup.root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_file(setup.link()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, setup.link()).unwrap();

    server.stop().unwrap();

    assert_eq!(
        std::fs::read_link(setup.link()).unwrap(),
        elsewhere,
        "a link that is no longer ours stays"
    );
}

/// An interrupt has to stop the server without owning it: the run itself still holds the `DataServer`.
#[test]
fn a_stopper_ends_the_server_and_cleans_up() {
    let setup = setup();
    let server = start_server(&setup, setup.project.path(), &options());
    let pid = diag_pid(&server);
    let sandbox = server.sandbox().to_path_buf();
    let stopper = server.stopper();
    // The signal watcher of `naves navmesh` owns one, so it crosses a thread.
    assert_send_sync(&stopper);

    // Twice: a signal can arrive while the normal stop is already running.
    stopper.stop();
    stopper.stop();

    // The stopper reaps nothing, so the fake DayZDiag stays a zombie of the run until that stops.
    wait_until("the fake DayZDiag to exit", || !alive(pid));
    assert!(!setup.link().exists(), "the mod link is gone");
    assert!(!sandbox.exists(), "the sandbox is gone");
    // The run that owns the server still finishes: a stop after the stopper is not an error.
    server.stop().unwrap();
    wait_until("the fake DayZDiag to be reaped", || !running(pid));
}

#[test]
fn a_stopper_leaves_a_foreign_link_alone() {
    let setup = setup();
    let server = start_server(&setup, setup.project.path(), &options());
    let pid = diag_pid(&server);
    let sandbox = server.sandbox().to_path_buf();
    let elsewhere = setup.root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_file(setup.link()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, setup.link()).unwrap();

    server.stopper().stop();

    assert_eq!(
        std::fs::read_link(setup.link()).unwrap(),
        elsewhere,
        "a link that is not ours stays"
    );
    assert!(!sandbox.exists(), "the sandbox is gone");
    wait_until("the fake DayZDiag to exit", || !alive(pid));
    server.stop().unwrap();
    assert_eq!(
        std::fs::read_link(setup.link()).unwrap(),
        elsewhere,
        "and the stop after the stopper keeps it too"
    );
}

/// Whether a value can be handed to another thread (the watcher thread of `naves navmesh`).
fn assert_send_sync<T: Send + Sync>(_value: &T) {}

#[test]
fn a_busy_data_port_fails_before_anything_is_created() {
    let setup = setup();
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    let opts = ServerOptions {
        data_port: port,
        ..ServerOptions::default()
    };

    let message = start_error(DataServer::start(
        &setup.env.tools(),
        setup.project.path(),
        WORLD,
        &opts,
    ));

    assert!(message.contains(&port.to_string()), "{message}");
    assert!(message.contains("in use"), "{message}");
    assert!(!setup.link().exists(), "no link");
    assert_eq!(setup.sandbox_count(), 0, "no sandbox");
    drop(busy);
}

#[test]
fn no_build_says_to_run_naves_build() {
    let setup = setup();
    let empty = TempDir::new().unwrap();

    let message = start_failure(&setup, empty.path(), &options());

    assert!(
        message.contains(&format!("naves build {}", empty.path().display())),
        "{message}"
    );
    assert_eq!(setup.sandbox_count(), 0, "no sandbox");
}

#[test]
fn wait_ready_retries_until_the_probe_answers() {
    let setup = setup();
    let opts = ServerOptions {
        start_timeout: Duration::from_secs(30),
        poll: Duration::from_millis(1),
        stable: 1,
        ..options()
    };
    let mut server = start_server(&setup, setup.project.path(), &opts);
    let port = server.host().port();
    let mut calls = 0_u32;

    server
        .wait_ready(&mut |host| {
            calls += 1;
            assert_eq!(host.name(), "127.0.0.1");
            assert_eq!(host.port(), port);
            if calls < 3 {
                return Err(std::io::Error::other("not yet"));
            }
            Ok(())
        })
        .unwrap();

    assert_eq!(calls, 3);
    server.stop().unwrap();
}

/// During the load the data server opens, answers, closes and opens again: one answer is not enough.
#[test]
fn wait_ready_wants_three_answers_in_a_row() {
    let setup = setup();
    let opts = ServerOptions {
        start_timeout: Duration::from_secs(30),
        poll: Duration::from_millis(1),
        stable: 3,
        ..options()
    };
    let mut server = start_server(&setup, setup.project.path(), &opts);
    // Ok, Err (the port closed again), then steady: the first answer is not taken as ready.
    let answers = [true, false, true, true, true];
    let mut calls = 0_usize;

    server
        .wait_ready(&mut |_host| {
            let ok = answers.get(calls).copied().unwrap_or(true);
            calls += 1;
            if ok {
                Ok(())
            } else {
                Err(std::io::Error::other("the port closed again"))
            }
        })
        .unwrap();

    assert_eq!(calls, 5, "one answer after the flapping port is not enough");
    server.stop().unwrap();
}

/// An answer that never comes three times in a row is a failure, and the message says what was missing.
#[test]
fn wait_ready_gives_up_when_the_answers_are_not_steady() {
    let setup = setup();
    let opts = ServerOptions {
        start_timeout: Duration::from_millis(50),
        poll: Duration::from_millis(1),
        stable: 3,
        ..options()
    };
    let mut server = start_server(&setup, setup.project.path(), &opts);
    let mut calls = 0_u32;

    let message = match server.wait_ready(&mut |_host| {
        calls += 1;
        if calls <= 2 {
            return Ok(());
        }
        Err(std::io::Error::other("connection refused again"))
    }) {
        Err(NavmeshError::Start(message)) => message,
        Err(other) => panic!("expected NavmeshError::Start, got {other}"),
        Ok(()) => panic!("two answers in a row are not steady"),
    };

    assert!(message.contains("did not answer steadily"), "{message}");
    assert!(message.contains("connection refused again"), "{message}");
    server.stop().unwrap();
}

#[test]
fn wait_ready_gives_up_and_names_the_log() {
    let setup = setup();
    let opts = ServerOptions {
        start_timeout: Duration::from_millis(50),
        poll: Duration::from_millis(1),
        ..options()
    };
    let mut server = start_server(&setup, setup.project.path(), &opts);
    // The server is up once the fake wrote its RPT; it just never serves a probe.
    let rpt = server.sandbox().join("profiles/fake.RPT");
    wait_until("the fake DayZDiag to write its RPT", || rpt.exists());

    let message = match server.wait_ready(&mut |_host| Err(std::io::Error::other("not there"))) {
        Err(NavmeshError::Start(message)) => message,
        Err(other) => panic!("expected NavmeshError::Start, got {other}"),
        Ok(()) => panic!("the wait should have given up"),
    };

    assert!(message.contains("fake navmesh data server"), "{message}");
    assert!(
        message.contains(&server.sandbox().display().to_string()),
        "the sandbox is named: {message}"
    );
    server.stop().unwrap();
}

#[test]
fn an_exited_server_is_reported_at_once() {
    let setup = setup();
    std::fs::write(setup.root.path().join("diag-exit-code"), "3").unwrap();
    let opts = ServerOptions {
        start_timeout: Duration::from_secs(60),
        poll: Duration::from_millis(100),
        ..options()
    };
    let mut server = start_server(&setup, setup.project.path(), &opts);
    let started = Instant::now();

    let message = match server.wait_ready(&mut |_host| Err(std::io::Error::other("not there"))) {
        Err(NavmeshError::Start(message)) => message,
        Err(other) => panic!("expected NavmeshError::Start, got {other}"),
        Ok(()) => panic!("the wait should have reported the exit"),
    };

    assert!(
        message.contains("exit status: 3"),
        "the exit status is named: {message}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "reported at once, not after the timeout: {:?}",
        started.elapsed()
    );
    server.stop().unwrap();
}
