// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the tools come from: the environment, then the settings, then the search.

#![cfg(unix)]

use std::ffi::OsString;
use std::path::PathBuf;

use naves_core::prefs::ToolPaths;
use naves_export::testing::FakeEnv;
use naves_export::tools::{
    Origin, ToolError, locate_game_preferring_with, locate_preferring_with, tool_origins_with,
};

fn env_of(pairs: Vec<(&'static str, PathBuf)>) -> impl Fn(&str) -> Option<OsString> {
    move |key| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone().into_os_string())
    }
}

fn settings_of(fakes: &FakeEnv) -> ToolPaths {
    ToolPaths {
        steam_root: Some(fakes.steam.clone()),
        dayz_server: Some(fakes.server.clone()),
        ..ToolPaths::default()
    }
}

#[test]
fn the_settings_beat_the_search() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    // nothing in the environment, nothing on PATH: only the settings know where everything is
    let tools = locate_preferring_with(&settings_of(&fakes), &env_of(vec![]), None).unwrap();
    assert_eq!(tools.dayz_server, fakes.server);
}

#[test]
fn the_environment_beats_the_settings() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    let other = tempfile::tempdir().unwrap();
    let second = FakeEnv::new(other.path()).unwrap();
    let env = env_of(vec![("DAYZ_SERVER", second.server.clone())]);
    let tools = locate_preferring_with(&settings_of(&fakes), &env, None).unwrap();
    assert_eq!(
        tools.dayz_server, second.server,
        "the variable wins for its tool"
    );
    assert_eq!(
        tools.binarize.steam_root, fakes.steam,
        "the settings still serve the rest"
    );
}

#[test]
fn a_path_in_the_settings_that_does_not_exist_names_the_setting() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    let mut paths = settings_of(&fakes);
    paths.proton = Some(root.path().join("gone/proton"));
    let err = locate_preferring_with(&paths, &env_of(vec![]), None).unwrap_err();
    assert!(matches!(err, ToolError::BadSetting { .. }), "{err}");
    let text = err.to_string();
    assert!(
        text.contains("Proton") && text.contains("gone/proton") && text.contains("settings"),
        "{text}"
    );
}

#[test]
fn without_a_setting_a_missing_tool_still_names_the_variable() {
    let err = locate_preferring_with(&ToolPaths::default(), &env_of(vec![]), None).unwrap_err();
    assert!(err.to_string().contains("STEAM_ROOT"), "{err}");
}

#[test]
fn origins_say_where_each_path_came_from() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    let common = fakes.steam.join("steamapps/common");
    let paths = ToolPaths {
        steam_root: Some(fakes.steam.clone()),
        dayz_tools: Some(common.join("DayZ Tools")),
        ..ToolPaths::default()
    };
    let env = env_of(vec![("DAYZ_SERVER", fakes.server.clone())]);
    let rows = tool_origins_with(&paths, &env, None);
    let from = |tool: &str| rows.iter().find(|r| r.tool == tool).unwrap().from;
    assert_eq!(from("DayZ Server"), Origin::Environment);
    assert_eq!(from("Steam"), Origin::Settings);
    assert_eq!(from("DayZ Tools"), Origin::Settings);
    // found under the Steam folder the settings name
    assert_eq!(from("Proton"), Origin::Found);
    assert_eq!(from("DayZ"), Origin::Found);
    let proton = rows.iter().find(|r| r.tool == "Proton").unwrap();
    assert_eq!(
        proton.path.as_deref(),
        Some(common.join("Proton Hotfix/proton").as_path())
    );
    assert_eq!(rows.len(), 5);
}

#[test]
fn a_tool_that_is_nowhere_is_missing() {
    let rows = tool_origins_with(&ToolPaths::default(), &env_of(vec![]), None);
    assert!(
        rows.iter()
            .all(|r| r.from == Origin::Missing && r.path.is_none()),
        "{rows:?}"
    );
}

#[test]
fn tools_are_found_without_dayzmake() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    let env = env_of(vec![
        ("STEAM_ROOT", fakes.steam.clone()),
        ("DAYZ_SERVER", fakes.server.clone()),
    ]);
    // no DAYZMAKE variable and no dayzmake anywhere: the lookup must still succeed
    let tools = naves_export::tools::Tools::locate_with(&env, None);
    assert_eq!(tools.unwrap().dayz_server, fakes.server);
}

#[test]
fn tool_origins_lists_no_dayzmake() {
    let rows = tool_origins_with(&ToolPaths::default(), &env_of(vec![]), None);
    assert!(rows.iter().all(|r| r.tool != "dayzmake"), "{rows:?}");
}

#[test]
fn the_game_folder_is_found_without_the_other_tools() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    let paths = settings_of(&fakes);
    std::fs::remove_dir_all(&fakes.server).unwrap();
    std::fs::remove_dir_all(fakes.steam.join("steamapps/common/DayZ Tools")).unwrap();
    assert!(locate_preferring_with(&paths, &env_of(vec![]), None).is_err());
    let cache = root.path().join("xdg");
    let env = env_of(vec![("XDG_CACHE_HOME", cache.clone())]);
    let dirs = locate_game_preferring_with(&paths, &env, None).unwrap();
    assert_eq!(dirs.dayz, fakes.steam.join("steamapps/common/DayZ"));
    assert_eq!(dirs.cache_dir, cache.join("naves"));
}

#[test]
fn the_game_folder_alone_needs_no_steam() {
    let root = tempfile::tempdir().unwrap();
    let env = env_of(vec![("DAYZ", root.path().to_path_buf())]);
    let dirs = locate_game_preferring_with(&ToolPaths::default(), &env, None).unwrap();
    assert_eq!(dirs.dayz, root.path());
}

#[test]
fn a_missing_game_folder_names_the_setting_or_the_variable() {
    let root = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(root.path()).unwrap();
    let mut paths = settings_of(&fakes);
    paths.dayz = Some(root.path().join("gone"));
    let err = locate_game_preferring_with(&paths, &env_of(vec![]), None).unwrap_err();
    assert!(
        matches!(
            err,
            ToolError::BadSetting {
                setting: "dayz",
                ..
            }
        ),
        "{err}"
    );
    std::fs::remove_dir_all(fakes.steam.join("steamapps/common/DayZ")).unwrap();
    let err = locate_game_preferring_with(&settings_of(&fakes), &env_of(vec![]), None).unwrap_err();
    assert!(
        matches!(err, ToolError::Missing { env: "DAYZ", .. }),
        "{err}"
    );
}
