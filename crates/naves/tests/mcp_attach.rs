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
