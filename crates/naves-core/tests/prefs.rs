// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The per-user settings file.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::prefs::{AgentCommand, PanelSide, Preferences, PrefsError, default_path};
use naves_core::project::Project;

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn a_missing_file_gives_the_defaults() {
    let d = dir();
    let prefs = Preferences::load(&default_path(d.path())).unwrap();
    assert_eq!(prefs, Preferences::default());
    assert!(prefs.shortcuts.is_empty());
    assert!(!prefs.map.invert_zoom);
    assert_eq!(prefs.map.fade_percent, 40);
    assert!((prefs.map.interface_scale - 1.0).abs() < f32::EPSILON);
    assert_eq!(prefs.map.start_base, "hillshade");
    assert!(prefs.tools.dayzmake.is_none());
}

#[test]
fn values_round_trip() {
    let d = dir();
    let path = default_path(d.path());
    let mut prefs = Preferences::default();
    prefs
        .shortcuts
        .insert("build".into(), "Ctrl+Shift+B".into());
    prefs.shortcuts.insert("tool.move".into(), String::new());
    prefs.map.invert_zoom = true;
    prefs.map.fade_percent = 25;
    prefs.map.interface_scale = 1.5;
    prefs.map.no_unfold_animation = true;
    prefs.map.start_base = "slope".into();
    prefs.map.start_layers = vec!["too_steep_to_walk".into()];
    prefs.tools.dayzmake = Some("/opt/dayzmake".into());
    prefs.tools.dayz_server = Some("/srv/dayz".into());
    prefs.save(&path).unwrap();
    assert_eq!(Preferences::load(&path).unwrap(), prefs);
}

#[test]
fn only_changed_values_are_written() {
    let d = dir();
    let path = default_path(d.path());
    Preferences::default().save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("fade_percent") && !text.contains("invert_zoom"),
        "{text}"
    );
    let mut prefs = Preferences::default();
    prefs.map.invert_zoom = true;
    prefs.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("invert_zoom = true") && !text.contains("fade_percent"),
        "{text}"
    );
}

#[test]
fn unknown_ids_survive_a_save() {
    let d = dir();
    let path = default_path(d.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[shortcuts]\n\"tool.from_the_future\" = \"Ctrl+J\"\nbuild = \"F9\"\n",
    )
    .unwrap();
    let mut prefs = Preferences::load(&path).unwrap();
    prefs.shortcuts.insert("help".into(), "F3".into());
    prefs.save(&path).unwrap();
    let again = Preferences::load(&path).unwrap();
    assert_eq!(again.shortcuts["tool.from_the_future"], "Ctrl+J");
    assert_eq!(again.shortcuts["build"], "F9");
    assert_eq!(again.shortcuts["help"], "F3");
}

#[test]
fn unknown_keys_survive_a_save() {
    let d = dir();
    let path = default_path(d.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "future = 1\n[map]\ninvert_zoom = true\nfuture_map = \"x\"\n[tools]\nfuture_tool = \"/x\"\n[ai]\nmode = \"approve\"\n",
    )
    .unwrap();
    let prefs = Preferences::load(&path).unwrap();
    prefs.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for needle in [
        "future = 1",
        "future_map = \"x\"",
        "future_tool = \"/x\"",
        "[ai]",
        "mode = \"approve\"",
        "invert_zoom = true",
    ] {
        assert!(text.contains(needle), "{needle} is lost: {text}");
    }
}

#[test]
fn a_damaged_file_is_an_error_and_is_not_overwritten() {
    let d = dir();
    let path = default_path(d.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "this is [not toml").unwrap();
    let err = Preferences::load(&path).unwrap_err();
    assert!(matches!(err, PrefsError::Syntax { .. }), "{err}");
    assert!(err.to_string().contains("settings.toml"), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is [not toml");
}

#[test]
fn saving_is_atomic() {
    let d = dir();
    let path = default_path(d.path());
    let mut prefs = Preferences::default();
    prefs.map.invert_zoom = true;
    prefs.save(&path).unwrap();
    prefs.map.invert_zoom = false;
    prefs.map.fade_percent = 10;
    prefs.save(&path).unwrap();
    let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["settings.toml"], "no temporary file is left");
    assert_eq!(Preferences::load(&path).unwrap().map.fade_percent, 10);
}

#[cfg(unix)]
#[test]
fn an_unwritable_folder_is_an_error_and_keeps_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    let path = default_path(d.path());
    let mut prefs = Preferences::default();
    prefs.map.fade_percent = 20;
    prefs.save(&path).unwrap();
    let folder = path.parent().unwrap();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    prefs.map.fade_percent = 30;
    let result = prefs.save(&path);
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    if nix_is_root() {
        return; // root writes anywhere; the case cannot be made
    }
    assert!(matches!(result, Err(PrefsError::Io { .. })), "{result:?}");
    assert_eq!(Preferences::load(&path).unwrap().map.fade_percent, 20);
}

#[cfg(unix)]
fn nix_is_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .is_ok_and(|s| s.lines().any(|l| l.starts_with("Uid:\t0\t")))
}

#[test]
fn out_of_range_values_are_clamped() {
    let parse = |text: &str| Preferences::parse(text).unwrap();
    assert_eq!(parse("[map]\nfade_percent = 200\n").map.fade_percent, 100);
    assert!((parse("[map]\ninterface_scale = 0.0\n").map.interface_scale - 0.5).abs() < 1e-6);
    assert!((parse("[map]\ninterface_scale = 9.0\n").map.interface_scale - 3.0).abs() < 1e-6);
    assert!((parse("[map]\ninterface_scale = nan\n").map.interface_scale - 1.0).abs() < 1e-6);
    let mut prefs = Preferences::default();
    prefs.map.fade_percent = 250;
    prefs.map.interface_scale = f32::NAN;
    let d = dir();
    let path = default_path(d.path());
    prefs.save(&path).unwrap();
    let back = Preferences::load(&path).unwrap();
    assert_eq!(back.map.fade_percent, 100);
    assert!((back.map.interface_scale - 1.0).abs() < 1e-6);
}

#[test]
fn the_project_file_format_is_untouched() {
    // the settings never reach naves.toml: a project with none of them still parses, and says nothing of them
    let text = toml::to_string(&Project::new("X", 1.0, 2.0, 1000.0)).unwrap();
    assert!(!text.contains("shortcuts") && !text.contains("invert_zoom"));
}

#[test]
fn the_old_armake2_key_is_read_as_dayzmake_and_not_written_back() {
    let d = dir();
    let path = default_path(d.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[tools]\narmake2 = \"/opt/armake2\"\nproton = \"/p\"\n",
    )
    .unwrap();
    let prefs = Preferences::load(&path).unwrap();
    assert_eq!(
        prefs.tools.dayzmake.as_deref(),
        Some("/opt/armake2".as_ref())
    );
    prefs.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("dayzmake = \"/opt/armake2\"") && !text.contains("armake2 ="),
        "{text}"
    );
}

#[test]
fn the_new_key_wins_over_the_old_one() {
    let prefs = Preferences::parse("[tools]\narmake2 = \"/old\"\ndayzmake = \"/new\"\n").unwrap();
    assert_eq!(prefs.tools.dayzmake.as_deref(), Some("/new".as_ref()));
    assert!(!prefs.tools.other.contains_key("armake2"));
}

#[test]
fn theme_round_trips() {
    use naves_core::prefs::ThemeChoice;
    for (choice, word) in [
        (ThemeChoice::Dark, "dark"),
        (ThemeChoice::Light, "light"),
        (ThemeChoice::System, "system"),
    ] {
        let parsed = Preferences::parse(&format!("[map]\ntheme = \"{word}\"\n")).unwrap();
        assert_eq!(parsed.map.theme, choice);
        let d = dir();
        let path = default_path(d.path());
        parsed.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        // the default is not written, the others are
        assert_eq!(
            text.contains("theme"),
            choice != ThemeChoice::Dark,
            "{text}"
        );
        assert_eq!(Preferences::load(&path).unwrap().map.theme, choice);
    }
    assert_eq!(Preferences::default().map.theme, ThemeChoice::Dark);
}

#[test]
fn the_selector_scope_is_kept_per_level() {
    use naves_core::prefs::SelectorScope;
    let text = "[map.selector_scope]\n\"level.buildings\" = \"everything\"\n";
    let parsed = Preferences::parse(text).unwrap();
    assert_eq!(
        parsed.map.selector_scope.get("level.buildings"),
        Some(&SelectorScope::Everything)
    );
    let d = dir();
    let path = default_path(d.path());
    parsed.save(&path).unwrap();
    assert_eq!(Preferences::load(&path).unwrap(), parsed);
    // nothing is written while every level shows what fits it
    let defaults = default_path(&d.path().join("other"));
    Preferences::default().save(&defaults).unwrap();
    assert!(
        !std::fs::read_to_string(&defaults)
            .unwrap()
            .contains("selector_scope")
    );
}

#[test]
fn brush_prefs_round_trip() {
    use naves_core::prefs::BrushPrefs;
    assert_eq!(Preferences::default().map.brush, BrushPrefs::default());
    assert!((BrushPrefs::default().radius_m - 20.0).abs() < 1e-9);
    assert!((BrushPrefs::default().raise_m - 2.0).abs() < 1e-9);
    assert!((BrushPrefs::default().strength - 0.5).abs() < 1e-9);
    let mut prefs = Preferences::default();
    prefs.map.brush.radius_m = 31.25;
    prefs.map.brush.raise_m = 0.5;
    prefs.map.brush.strength = 0.25;
    let d = dir();
    let path = default_path(d.path());
    prefs.save(&path).unwrap();
    assert_eq!(Preferences::load(&path).unwrap().map.brush, prefs.map.brush);
    // the default is not written
    Preferences::default().save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("brush"));
}

#[test]
fn bad_brush_prefs_fall_back() {
    use naves_core::prefs::BrushPrefs;
    let text = "[map.brush]\nradius_m = 0.0\nraise_m = 99.0\nstrength = 0.25\n";
    let (prefs, notes) = Preferences::parse_with_notes(text).unwrap();
    let default = BrushPrefs::default();
    assert!((prefs.map.brush.radius_m - default.radius_m).abs() < 1e-9);
    assert!((prefs.map.brush.raise_m - default.raise_m).abs() < 1e-9);
    assert!(
        (prefs.map.brush.strength - 0.25).abs() < 1e-9,
        "a good value stays"
    );
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("radius"), "{notes:?}");
    assert!(notes[1].contains("raise"), "{notes:?}");
    let (prefs, notes) = Preferences::parse_with_notes("[map.brush]\nstrength = nan\n").unwrap();
    assert!((prefs.map.brush.strength - default.strength).abs() < 1e-9);
    assert_eq!(notes.len(), 1);
    // `parse` falls back too
    let parsed = Preferences::parse(text).unwrap();
    assert!((parsed.map.brush.radius_m - default.radius_m).abs() < 1e-9);
    let d = dir();
    let path = default_path(d.path());
    std::fs::write(&path, text).unwrap();
    let (loaded, notes) = Preferences::load_with_notes(&path).unwrap();
    assert_eq!(
        loaded.map.brush.radius_m.to_bits(),
        default.radius_m.to_bits()
    );
    assert_eq!(notes.len(), 2);
}

#[test]
fn agent_prefs_round_trip() {
    let d = dir();
    let path = default_path(d.path());
    assert!(Preferences::default().agent.editor_access);
    Preferences::default().save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("editor_access") && !text.contains("[agent]"),
        "{text}"
    );
    let mut prefs = Preferences::default();
    prefs.agent.editor_access = false;
    prefs.save(&path).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("editor_access = false")
    );
    assert_eq!(Preferences::load(&path).unwrap(), prefs);
}

#[test]
fn agents_round_trip() {
    let d = dir();
    let path = default_path(d.path());
    Preferences::default().save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("use =") && !text.contains("agents"),
        "{text}"
    );
    let mut prefs = Preferences::default();
    prefs.agent.use_agent = Some("claude".into());
    prefs.agent.agents = vec![
        AgentCommand {
            id: "claude".into(),
            name: "Claude Code".into(),
            command: "/usr/bin/claude-acp".into(),
            args: vec!["--acp".into()],
        },
        AgentCommand {
            id: "codex-1".into(),
            name: "Codex".into(),
            command: "codex".into(),
            args: Vec::new(),
        },
    ];
    prefs.save(&path).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("use = \"claude\"")
    );
    assert_eq!(Preferences::load(&path).unwrap(), prefs);
}

#[test]
fn a_blank_argument_is_dropped_on_load() {
    // phase 4 wrote `args = [""]` for an argument row left empty, and no agent needs one
    let text = "[[agent.agents]]\nid = \"claude\"\nname = \"Claude Code\"\ncommand = \
                \"claude-agent-acp\"\nargs = [\"\", \"--acp\", \"  \", \"a b\"]\n";
    let prefs = Preferences::parse(text).unwrap();
    assert_eq!(
        prefs.agent.agents[0].args,
        ["--acp".to_string(), "a b".to_string()],
        "blank arguments go, one with spaces inside stays as it is"
    );
}

#[test]
fn agent_limits_are_checked() {
    let entry = |id: &str, name: &str, args: &str| {
        format!(
            "[[agent.agents]]\nid = \"{id}\"\nname = \"{name}\"\ncommand = \"a\"\nargs = [{args}]\n"
        )
    };
    let many: String = (0..33).map(|i| entry(&format!("a{i}"), "A", "")).collect();
    let err = Preferences::parse(&many).unwrap_err().to_string();
    assert!(err.contains("agents"), "{err}");

    let err = Preferences::parse(&entry("Claude!", "A", ""))
        .unwrap_err()
        .to_string();
    assert!(err.contains("id"), "{err}");

    let long_name = "n".repeat(1025);
    let err = Preferences::parse(&entry("claude", &long_name, ""))
        .unwrap_err()
        .to_string();
    assert!(err.contains("name"), "{err}");

    let args: Vec<String> = (0..65).map(|i| format!("\"a{i}\"")).collect();
    let err = Preferences::parse(&entry("claude", "A", &args.join(", ")))
        .unwrap_err()
        .to_string();
    assert!(err.contains("arguments"), "{err}");

    let ok = Preferences::parse(&entry("claude", &"n".repeat(1024), "\"-x\"")).unwrap();
    assert_eq!(ok.agent.agents.len(), 1);
}

#[test]
fn agent_command_check_names_the_field() {
    let entry = |id: &str, command: &str, args: Vec<String>| AgentCommand {
        id: id.to_string(),
        name: "A".to_string(),
        command: command.into(),
        args,
    };
    assert!(
        entry("claude", "claude-agent-acp", Vec::new())
            .check()
            .is_ok()
    );

    // the limits the file is read with, said the way the tab under the row says them
    let err = entry("Claude!", "claude", Vec::new()).check().unwrap_err();
    assert!(err.contains("id"), "{err}");
    let err = entry(
        "claude",
        "claude",
        (0..65).map(|i| format!("-a{i}")).collect(),
    )
    .check()
    .unwrap_err();
    assert!(err.contains("arguments"), "{err}");
    let err = entry("claude", "", Vec::new()).check().unwrap_err();
    assert!(err.contains("command"), "{err}");
    // the loader uses the same check: a file with an empty command is damaged
    let err =
        Preferences::parse("[[agent.agents]]\nid = \"claude\"\nname = \"A\"\ncommand = \"\"\n")
            .unwrap_err()
            .to_string();
    assert!(err.contains("command"), "{err}");
}

#[test]
fn panel_keys_round_trip_and_clamp() {
    let d = dir();
    let path = default_path(d.path());
    Preferences::default().save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("panel"), "defaults are not written: {text}");

    // the three keys: a width below the limit is clamped on load, and `250` is read like `250.0`
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[agent]\npanel = \"left\"\npanel_width = 250\npanel_open = true\n",
    )
    .unwrap();
    let prefs = Preferences::load(&path).unwrap();
    assert_eq!(prefs.agent.panel, PanelSide::Left);
    assert!((prefs.agent.panel_width - 320.0).abs() < f32::EPSILON);
    assert!(prefs.agent.panel_open);

    let width = |text: &str| Preferences::parse(text).unwrap().agent.panel_width;
    assert!((width("[agent]\npanel_width = 400\n") - 400.0).abs() < f32::EPSILON);
    assert!((width("[agent]\npanel_width = 400.0\n") - 400.0).abs() < f32::EPSILON);
    assert!((width("[agent]\npanel_width = 9000.0\n") - 2000.0).abs() < f32::EPSILON);

    // what differs from the default is written and read back
    let mut prefs = Preferences::default();
    prefs.agent.panel = PanelSide::Left;
    prefs.agent.panel_width = 500.0;
    prefs.agent.panel_open = true;
    prefs.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for needle in [
        "panel = \"left\"",
        "panel_width = 500.0",
        "panel_open = true",
    ] {
        assert!(text.contains(needle), "{needle} is lost: {text}");
    }
    assert_eq!(Preferences::load(&path).unwrap(), prefs);

    // a side that is neither left nor right is a damaged section, as the other agent values are
    let err = Preferences::parse("[agent]\npanel = \"up\"\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("panel"), "{err}");
}

#[test]
fn old_agent_sections_still_load() {
    let d = dir();
    let path = default_path(d.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "[agent]\neditor_access = false\n").unwrap();
    let prefs = Preferences::load(&path).unwrap();
    assert!(!prefs.agent.editor_access);
    assert!(prefs.agent.use_agent.is_none());
    assert_eq!(prefs.agent.agents, Vec::new());

    std::fs::write(
        &path,
        "[agent]\nfuture_key = 1\n[agent.future]\nx = \"y\"\n",
    )
    .unwrap();
    let prefs = Preferences::load(&path).unwrap();
    assert!(prefs.agent.editor_access);
    prefs.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for needle in ["future_key = 1", "x = \"y\""] {
        assert!(text.contains(needle), "{needle} is lost: {text}");
    }
}
