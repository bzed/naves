// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves mcp --attach <endpoint>`: the byte bridge to a running editor, against a fake editor.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use assert_cmd::Command as AssertCommand;
use naves_core::mcp_token::{TOKEN_ENV, Token};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::process::Command;

/// How long a test waits for the child: far above any real run, so only a hang trips it.
const HANG_GUARD: Duration = Duration::from_mins(10);

fn bridge(home: &Path, endpoint: &Path, token: Option<&Token>) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_naves"));
    cmd.arg("mcp")
        .arg("--attach")
        .arg(endpoint)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(token) = token {
        cmd.env(TOKEN_ENV, token.to_hex());
    }
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd
}

fn assert_no_secret(out: &[u8], err: &[u8], token: &Token, endpoint: &Path) {
    let all = [out, err].concat();
    let text = String::from_utf8_lossy(&all);
    assert!(!text.contains(&token.to_hex()), "token printed: {text}");
    assert!(
        !text.contains(endpoint.to_str().unwrap()),
        "endpoint printed: {text}"
    );
}

#[tokio::test]
async fn the_bridge_sends_the_token_then_copies_both_ways() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("mcp.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let token = Token::generate().unwrap();

    let mut child = bridge(dir.path(), &sock, Some(&token)).spawn().unwrap();
    let (stream, _) = tokio::time::timeout(HANG_GUARD, listener.accept())
        .await
        .unwrap()
        .unwrap();
    let (rd, mut wr) = stream.into_split();
    let mut rd = BufReader::new(rd);
    let mut line = String::new();
    rd.read_line(&mut line).await.unwrap();
    assert_eq!(line, format!("{}\n", token.to_hex()));

    // echo every byte
    let echo = tokio::spawn(async move {
        let mut buf = [0_u8; 64];
        loop {
            let n = rd.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            wr.write_all(&buf[..n]).await.unwrap();
        }
    });

    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"hello\n").await.unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut got = String::new();
    tokio::time::timeout(HANG_GUARD, stdout.read_line(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, "hello\n");

    // stdin closing is seen by the editor as the client leaving
    drop(stdin);
    tokio::time::timeout(HANG_GUARD, echo)
        .await
        .unwrap()
        .unwrap();
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(out.status.success());
    assert_no_secret(&[], &out.stderr, &token, &sock);
}

#[tokio::test]
async fn the_bridge_exits_when_the_editor_closes() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("mcp.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let token = Token::generate().unwrap();

    let mut child = bridge(dir.path(), &sock, Some(&token)).spawn().unwrap();
    let stdin = child.stdin.take().unwrap(); // stays open: only the editor leaves
    let (stream, _) = tokio::time::timeout(HANG_GUARD, listener.accept())
        .await
        .unwrap()
        .unwrap();
    // the editor takes the token line, then leaves
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).await.unwrap();
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    drop(stdin);
    assert!(out.status.success(), "{:?}", out.status);
    assert_no_secret(&out.stdout, &out.stderr, &token, &sock);
}

#[tokio::test]
async fn the_bridge_says_the_editor_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("none.sock");
    let token = Token::generate().unwrap();
    let out = tokio::time::timeout(HANG_GUARD, bridge(dir.path(), &sock, Some(&token)).output())
        .await
        .unwrap()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("cannot reach the Náves editor"), "{err}");
    assert_no_secret(&out.stdout, &out.stderr, &token, &sock);
}

#[tokio::test]
async fn the_bridge_never_prints_the_token() {
    // a malformed token variable: the message must not echo it either
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("mcp.sock");
    let secret = "not-a-token-0123456789";
    let out = tokio::time::timeout(
        HANG_GUARD,
        bridge(dir.path(), &sock, None)
            .env(TOKEN_ENV, secret)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!out.status.success());
    let all = [out.stdout, out.stderr].concat();
    assert!(!String::from_utf8_lossy(&all).contains(secret));
}

#[tokio::test]
async fn the_bridge_needs_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("mcp.sock");
    let out = tokio::time::timeout(HANG_GUARD, bridge(dir.path(), &sock, None).output())
        .await
        .unwrap()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("NAVES_MCP_TOKEN"), "{err}");
}

/// `HOME` and the XDG folders inside `home`, so that no test reads or writes the user's own.
fn private_env(home: &Path) -> Vec<(&'static str, std::path::PathBuf)> {
    vec![
        ("HOME", home.to_path_buf()),
        ("XDG_CONFIG_HOME", home.join(".config")),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_DATA_HOME", home.join(".local/share")),
    ]
}

#[test]
fn attach_and_a_folder_conflict() {
    let home = tempfile::tempdir().unwrap();
    AssertCommand::cargo_bin("naves")
        .unwrap()
        .envs(private_env(home.path()))
        .args(["mcp", "somedir", "--attach", "x"])
        .assert()
        .failure();
}

#[test]
fn neither_a_folder_nor_attach_is_an_error() {
    let home = tempfile::tempdir().unwrap();
    let out = AssertCommand::cargo_bin("naves")
        .unwrap()
        .envs(private_env(home.path()))
        .args(["mcp"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("give a project folder"), "{err}");
}

// The bare `--attach`: the editor is found through the discovery files.

use naves_core::editor_discovery::EditorFile;

/// A fake editor: a listening socket, and its discovery file in `runtime/naves-editors`.
struct FakeEditor {
    listener: UnixListener,
    token: Token,
    sock: std::path::PathBuf,
}

fn editors_folder(runtime: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt as _;
    let folder = runtime.join("naves-editors");
    // private, as the editor makes it
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .unwrap();
    folder
}

fn live_editor(runtime: &Path, project: &Path, started: u64) -> FakeEditor {
    let sock = runtime.join(format!("live-{started}.sock"));
    let listener = UnixListener::bind(&sock).unwrap();
    let token = Token::generate().unwrap();
    write_file(runtime, project, &sock, &token, started);
    FakeEditor {
        listener,
        token,
        sock,
    }
}

fn write_file(runtime: &Path, project: &Path, sock: &Path, token: &Token, started: u64) {
    let file = EditorFile {
        project: project.canonicalize().unwrap(),
        endpoint: sock.to_string_lossy().into_owned(),
        token: token.to_hex(),
        started,
    };
    let name = format!("{started:016x}.json");
    std::fs::write(editors_folder(runtime).join(name), file.to_json()).unwrap();
}

fn bare(home: &Path, runtime: &Path, cwd: &Path, extra: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_naves"));
    cmd.arg("mcp")
        .arg("--attach")
        .args(extra)
        .current_dir(cwd)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_RUNTIME_DIR", runtime)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd
}

/// How long a test waits for the bridge to connect: it fails at once when the bridge ends instead.
const CONNECT_DEADLINE: Duration = Duration::from_secs(30);

/// Accepts one client and returns the line it sent first. Fails at once, with the bridge's standard error, when
/// the bridge ends without connecting.
async fn first_line(editor: &FakeEditor, child: &mut tokio::process::Child) -> String {
    let accepted: Result<_, String> = tokio::select! {
        r = editor.listener.accept() => Ok(r.unwrap().0),
        status = child.wait() => {
            let mut err = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                stderr.read_to_string(&mut err).await.unwrap();
            }
            Err(format!("the bridge ended ({status:?}) without connecting: {err}"))
        }
        () = tokio::time::sleep(CONNECT_DEADLINE) => Err("the bridge did not connect".to_string()),
    };
    let mut line = String::new();
    BufReader::new(accepted.unwrap())
        .read_line(&mut line)
        .await
        .unwrap();
    line
}

#[tokio::test]
async fn the_bare_attach_finds_the_editor_of_its_folder() {
    let root = tempfile::tempdir().unwrap();
    let (pa, pb) = (root.path().join("a"), root.path().join("b"));
    std::fs::create_dir_all(pb.join("deep")).unwrap();
    std::fs::create_dir_all(&pa).unwrap();
    // A is the newer editor, but the client runs inside B
    let a = live_editor(root.path(), &pa, 200);
    let b = live_editor(root.path(), &pb, 100);
    let mut child = bare(root.path(), root.path(), &pb.join("deep"), &[])
        .spawn()
        .unwrap();
    let line = first_line(&b, &mut child).await;
    assert_eq!(line, format!("{}\n", b.token.to_hex()));
    drop(a);
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
}

#[tokio::test]
async fn project_picks_the_editor_of_that_folder() {
    let root = tempfile::tempdir().unwrap();
    let (pa, pb) = (root.path().join("a"), root.path().join("b"));
    std::fs::create_dir_all(&pa).unwrap();
    std::fs::create_dir_all(&pb).unwrap();
    let a = live_editor(root.path(), &pa, 200);
    let _b = live_editor(root.path(), &pb, 100);
    let mut child = bare(
        root.path(),
        root.path(),
        &pb,
        &["--project", pa.to_str().unwrap()],
    )
    .spawn()
    .unwrap();
    assert_eq!(
        first_line(&a, &mut child).await,
        format!("{}\n", a.token.to_hex())
    );
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
}

#[tokio::test]
async fn a_stale_editor_is_skipped() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path().join("p");
    std::fs::create_dir_all(&p).unwrap();
    // the newer file points at a socket that is gone
    let live = live_editor(root.path(), &p, 100);
    let gone = root.path().join("gone.sock");
    write_file(root.path(), &p, &gone, &Token::generate().unwrap(), 300);
    let mut child = bare(root.path(), root.path(), &p, &[]).spawn().unwrap();
    assert_eq!(
        first_line(&live, &mut child).await,
        format!("{}\n", live.token.to_hex())
    );
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
}

#[tokio::test]
async fn a_damaged_file_is_skipped() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path().join("p");
    std::fs::create_dir_all(&p).unwrap();
    let live = live_editor(root.path(), &p, 100);
    let folder = editors_folder(root.path());
    std::fs::write(folder.join("0000000000000bad.json"), "garbage").unwrap();
    std::fs::write(folder.join("0000000000000bee.json"), vec![b' '; 8192]).unwrap();
    let mut child = bare(root.path(), root.path(), &p, &[]).spawn().unwrap();
    assert_eq!(
        first_line(&live, &mut child).await,
        format!("{}\n", live.token.to_hex())
    );
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
}

#[tokio::test]
async fn no_editor_says_not_running() {
    let root = tempfile::tempdir().unwrap();
    let out = tokio::time::timeout(
        HANG_GUARD,
        bare(root.path(), root.path(), root.path(), &[]).output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("cannot reach the Náves editor"), "{err}");
}

#[tokio::test]
async fn the_bare_attach_never_prints_secrets() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path().join("p");
    std::fs::create_dir_all(&p).unwrap();
    // one live editor that leaves at once, and one stale
    let live = live_editor(root.path(), &p, 100);
    let gone = root.path().join("gone.sock");
    let stale_token = Token::generate().unwrap();
    write_file(root.path(), &p, &gone, &stale_token, 300);
    let mut child = bare(root.path(), root.path(), &p, &[]).spawn().unwrap();
    first_line(&live, &mut child).await;
    let out = tokio::time::timeout(HANG_GUARD, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert_no_secret(&out.stdout, &out.stderr, &live.token, &live.sock);
    assert_no_secret(&out.stdout, &out.stderr, &stale_token, &gone);

    // and when nothing answers
    let live_sock = live.sock.clone();
    drop(live);
    std::fs::remove_file(live_sock).unwrap();
    let out = tokio::time::timeout(HANG_GUARD, bare(root.path(), root.path(), &p, &[]).output())
        .await
        .unwrap()
        .unwrap();
    assert!(!out.status.success());
    assert_no_secret(&out.stdout, &out.stderr, &stale_token, &gone);
}

#[test]
fn project_needs_the_bare_attach() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["mcp", "--attach", "somewhere", "--project", "/tmp"][..],
        &["mcp", "somedir", "--project", "/tmp"][..],
    ] {
        AssertCommand::cargo_bin("naves")
            .unwrap()
            .envs(private_env(home.path()))
            .args(args)
            .assert()
            .failure();
    }
}
