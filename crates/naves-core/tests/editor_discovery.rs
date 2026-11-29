// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The discovery file of a running editor: its format, and which editor a client should try first.

use std::path::{Path, PathBuf};

use naves_core::editor_discovery::{EditorFile, MAX_FILE, candidates, parse};

/// A platform-absolute path for a Unix-style test path: Windows needs a drive letter to call it absolute.
fn abs(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{path}")
    } else {
        path.to_owned()
    }
}

fn file(project: &str, started: u64) -> EditorFile {
    EditorFile {
        project: PathBuf::from(abs(project)),
        endpoint: format!("/run/user/1000/naves-{started}/mcp.sock"),
        token: "ab".repeat(32),
        started,
    }
}

fn projects(files: &[EditorFile]) -> Vec<PathBuf> {
    files.iter().map(|f| f.project.clone()).collect()
}

#[test]
fn a_file_round_trips() {
    let f = file("/work/a", 7);
    let back = parse(f.to_json().as_bytes()).unwrap();
    assert_eq!(back, f);
    let shown = format!("{f:?}");
    assert!(!shown.contains(&f.token), "{shown}");
    assert!(!shown.contains(&f.endpoint), "{shown}");
}

#[test]
fn bad_files_are_refused() {
    let good = file("/work/a", 7).to_json();
    let unknown = good.replacen('{', "{\"extra\": 1, ", 1);
    assert!(parse(unknown.as_bytes()).is_err());
    let format2 = good.replace("\"format\":1", "\"format\":2");
    assert_ne!(format2, good, "the test must change something");
    assert!(parse(format2.as_bytes()).is_err());
    let mut huge = good.clone().into_bytes();
    huge.resize(MAX_FILE + 1, b' ');
    assert!(parse(&huge).is_err());
    assert!(parse(b"not json").is_err());
    let short_token = good.replace(&"ab".repeat(32), "abcd");
    assert!(parse(short_token.as_bytes()).is_err());
    let relative = file("work/a", 7).to_json();
    assert!(parse(relative.as_bytes()).is_err());
}

#[test]
fn an_error_does_not_echo_the_content() {
    let secret = "ab".repeat(32);
    let text = format!(
        "{{\"format\":1,\"project\":\"/a\",\"endpoint\":\"e\",\"token\":\"{secret}\",\"started\":\"{secret}\"}}"
    );
    let err = parse(text.as_bytes()).unwrap_err().to_string();
    assert!(!err.contains(&secret), "{err}");
}

#[test]
fn the_editor_of_the_working_folder_comes_first() {
    let files = vec![
        file("/work/a", 5),
        file("/work/b", 1),
        file("/work/b/inner", 2),
        file("/work/c", 9),
    ];
    let order = candidates(files, Path::new(&abs("/work/b/inner/deep")), None);
    assert_eq!(
        projects(&order),
        // the editors that contain the folder, the deepest first; then the rest, newest first
        ["/work/b/inner", "/work/b", "/work/c", "/work/a"].map(|p| PathBuf::from(abs(p)))
    );
}

#[test]
fn project_picks_exactly() {
    let files = vec![file("/work/a", 5), file("/work/b", 1), file("/work/ab", 9)];
    let order = candidates(
        files,
        Path::new(&abs("/work/b")),
        Some(Path::new(&abs("/work/a"))),
    );
    assert_eq!(projects(&order), [PathBuf::from(abs("/work/a"))]);
}

#[test]
fn a_sibling_with_the_same_prefix_is_not_the_working_folder() {
    let files = vec![file("/work/ab", 9), file("/work/a", 1)];
    let order = candidates(files, Path::new(&abs("/work/a/x")), None);
    assert_eq!(
        projects(&order),
        ["/work/a", "/work/ab"].map(|p| PathBuf::from(abs(p)))
    );
}
