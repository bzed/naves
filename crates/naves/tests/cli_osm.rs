// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `naves osm import` command, run as the real binary on synthetic OSM extracts.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use naves_core::edits::ElementId;
use naves_core::edits::ways::{By, WayAction, WayEdit, WayEdits, fingerprint};
use naves_core::project::Project;
use naves_formats::osm::{Node, OsmData, Way};
use naves_formats::osm_pbf::{PbfHeader, write_pbf};

/// `naves` with `HOME` and the XDG folders in a temporary folder, so nothing outside it is touched, and with a proxy
/// that nothing listens at for everything but this machine, so that no test reaches the network.
fn naves(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("naves").unwrap();
    cmd.env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("PATH", home.join("no-bin"))
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1,localhost");
    // keep coverage runs from writing profile data into the working directory
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd
}

fn stdout(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(assert.get_output().stdout.clone()).unwrap()
}

fn stderr(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(assert.get_output().stderr.clone()).unwrap()
}

/// Way 1 (nodes 1 and 2) near the centre of the project; its tags are `tags`.
fn extract(tags: &[(&str, &str)]) -> OsmData {
    let mut d = OsmData::default();
    for (id, lat) in [(1, 47.0), (2, 47.001)] {
        d.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon: 12.0,
                tags: BTreeMap::new(),
            },
        );
    }
    d.ways.insert(
        1,
        Way {
            id: 1,
            nodes: vec![1, 2],
            tags: tags
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        },
    );
    d
}

fn write_extract(project: &Path, tags: &[(&str, &str)]) {
    let path = project.join("osm/a.osm.pbf");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let header = PbfHeader {
        replication_timestamp: Some(1_700_000_000),
        bbox: None,
    };
    write_pbf(
        &extract(tags),
        &header,
        std::fs::File::create(path).unwrap(),
    )
    .unwrap();
}

/// A project at 47.0,12.0 whose `[sources] osm` lists `osm/a.osm.pbf` (unless `with_source` is false).
fn project(home: &Path, with_source: bool) -> PathBuf {
    let dir = home.join("proj");
    naves(home)
        .args(["new"])
        .arg(&dir)
        .args([
            "--name",
            "Copy",
            "--center",
            "47.0,12.0",
            "--extent",
            "2000",
        ])
        .assert()
        .success();
    if with_source {
        write_extract(&dir, &[("highway", "residential")]);
        let mut p = Project::load(&dir).unwrap();
        p.sources.osm = vec![PathBuf::from("osm/a.osm.pbf")];
        p.save(&dir).unwrap();
    }
    dir
}

#[test]
fn osm_import_creates_the_copy() {
    let home = tempfile::tempdir().unwrap();
    let dir = project(home.path(), true);
    let out = naves(home.path())
        .args(["osm", "import"])
        .arg(&dir)
        .assert()
        .success();
    assert!(
        stdout(&out).contains("Imported 2 nodes, 1 ways, 0 relations into osm/copy.osm.pbf."),
        "{}",
        stdout(&out)
    );
    assert!(dir.join("osm/copy.osm.pbf").is_file());
    assert!(dir.join("osm/copy.toml").is_file());
    // progress goes to standard error, one line per pass over the extract
    assert!(
        stderr(&out).contains("Reading the OSM extracts, pass 1:"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn osm_import_again_is_up_to_date() {
    let home = tempfile::tempdir().unwrap();
    let dir = project(home.path(), true);
    naves(home.path())
        .args(["osm", "import"])
        .arg(&dir)
        .assert()
        .success();
    let out = naves(home.path())
        .args(["osm", "import"])
        .arg(&dir)
        .assert()
        .success();
    assert!(
        stdout(&out).contains("The copy already covers the map; nothing to do."),
        "{}",
        stdout(&out)
    );
}

#[test]
fn osm_import_refresh_lists_changed_edits() {
    let home = tempfile::tempdir().unwrap();
    let dir = project(home.path(), true);
    // an edit of way 1 that was made on the original tags
    let original = extract(&[("highway", "residential")]);
    let way = &original.ways[&1];
    let mut edits = WayEdits::default();
    edits.ways.push(WayEdit {
        id: ElementId::from_raw(1).unwrap(),
        action: WayAction::Modify,
        tags: way.tags.clone(),
        nodes: way
            .nodes
            .iter()
            .map(|&n| ElementId::from_raw(n).unwrap())
            .collect(),
        base: Some(fingerprint(&way.tags, &way.nodes)),
        by: By::User,
    });
    edits.save(&dir).unwrap();
    naves(home.path())
        .args(["osm", "import"])
        .arg(&dir)
        .assert()
        .success();

    // the extract changes the tags of way 1
    write_extract(&dir, &[("highway", "primary")]);
    let out = naves(home.path())
        .args(["osm", "import", "--refresh"])
        .arg(&dir)
        .assert()
        .success();
    let text = stdout(&out);
    assert!(
        text.contains("Refreshed: 2 nodes, 1 ways, 0 relations"),
        "{text}"
    );
    assert!(text.contains("w1"), "{text}");
    assert!(text.contains("still apply"), "{text}");
}

#[test]
fn osm_import_without_sources_fails() {
    let home = tempfile::tempdir().unwrap();
    let dir = project(home.path(), false);
    let out = naves(home.path())
        .args(["osm", "import"])
        .arg(&dir)
        .assert()
        .failure();
    assert!(stderr(&out).contains("[sources] osm"), "{}", stderr(&out));
}
