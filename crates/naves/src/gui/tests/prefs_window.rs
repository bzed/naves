// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings window, the shortcut bindings and the per-user file behind them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use naves_core::prefs::{AgentCommand, Preferences, ToolPaths, default_path};
use naves_core::render::MapLayer;
use naves_export::tools::{Origin, ToolOrigin};

use super::*;
use crate::gui::levels::Level;
use crate::gui::shortcuts::{Action, Binding, Bindings, SHORTCUTS};
use crate::gui::testing::{FAKE_LEVEL, FakeViewport};
use crate::gui::viewport::ViewEvent;
use crate::gui::viewport::Viewport;
use crate::gui::viewport::map::MapViewport;

fn settings_file(root: &Path) -> PathBuf {
    default_path(&root.join("config/naves"))
}

fn write_settings(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// An app that keeps its settings in a file below `root`.
fn started(root: &Path, text: Option<&str>) -> (Harness<'static, NavesApp>, PathBuf) {
    let dir = project(root);
    let path = settings_file(root);
    if let Some(text) = text {
        write_settings(&path, text);
    }
    let app = app(root, &dir).with_preferences(path.clone());
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    (h, path)
}

fn open_window(h: &mut Harness<'_, NavesApp>) {
    h.get_by_role_and_label(Role::Button, "Settings").click();
    // the window takes a few frames to find its size
    h.run_steps(8);
}

fn tab(h: &mut Harness<'_, NavesApp>, name: &str) {
    h.get_by_role_and_label(Role::Tab, name).click();
    h.run_steps(3);
}

fn is_open(h: &Harness<'_, NavesApp>) -> bool {
    h.query_by_label_contains("These apply to every project")
        .is_some()
}

/// Steps the harness until `done` holds or a generous deadline passes.
fn run_until(harness: &mut Harness<'_, NavesApp>, done: impl Fn(&NavesApp) -> bool) {
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while !done(harness.state()) {
        assert!(Instant::now() < deadline, "timed out waiting for the GUI");
        harness.step();
        std::thread::yield_now();
    }
}

/// Clicks the key of the row, after scrolling the long list to it.
fn choose(h: &mut Harness<'_, NavesApp>, row: &str) {
    h.get_by_label_contains(&format!("{row} shortcut"))
        .scroll_to_me();
    h.run_steps(6);
    h.get_by_label_contains(&format!("{row} shortcut")).click();
    h.run_steps(2);
}

fn rebind(h: &mut Harness<'_, NavesApp>, row: &str, key: Key, modifiers: Modifiers) {
    choose(h, row);
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn saved(path: &Path) -> Preferences {
    Preferences::load(path).unwrap()
}

fn level(h: &Harness<'_, NavesApp>) -> Level {
    h.state().panel.active
}

// ---- opening and closing ----

#[test]
fn the_button_and_f2_open_the_window() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    assert!(!is_open(&h));
    open_window(&mut h);
    assert!(is_open(&h));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!is_open(&h));
    h.key_press(Key::F2);
    h.run_steps(3);
    assert!(is_open(&h));
}

#[test]
fn esc_closes_it() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!is_open(&h));
}

#[test]
fn shortcuts_do_not_fire_while_it_is_open() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    h.key_press(Key::Num1);
    h.key_press_modifiers(Modifiers::CTRL, Key::B);
    h.run_steps(3);
    assert_eq!(level(&h), Level::Project);
    assert!(h.state().log.is_empty(), "no build was started");
}

#[test]
fn after_esc_the_keyboard_reaches_the_map_again() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!is_open(&h));
    h.key_press(Key::Num2);
    h.run_steps(3);
    assert_eq!(level(&h), Level::Ground, "the level keys work again");
}

#[test]
fn the_modal_blocks_the_map_behind_it() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    // the map shows once the heightmap job — a thread — has loaded the data
    run_until(&mut h, |app| app.seen_rect != egui::Rect::NOTHING);
    let pos = h.state().seen_rect.center();
    open_window(&mut h);
    // drag over the map behind the modal
    h.hover_at(pos);
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(1);
    h.hover_at(pos + egui::vec2(40.0, 0.0));
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: pos + egui::vec2(40.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(
        h.state()
            .seen_events
            .iter()
            .all(|e| matches!(e, ViewEvent::Left)),
        "the modal must block the map behind it, but the map saw input: {:?}",
        h.state().seen_events
    );
}

#[test]
fn a_click_on_the_backdrop_while_a_key_is_chosen_does_not_close_it() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    // start listening for a new key, and press none: the choice is still open
    choose(&mut h, "Build");
    // a click on the dimmed ground must not throw the window away
    let corner = egui::pos2(4.0, 4.0);
    h.hover_at(corner);
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: corner,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: corner,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(
        is_open(&h),
        "the window must stay open while a key is being chosen"
    );
}

#[test]
fn no_setting_changes_the_project_file() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    let before = std::fs::read(root.path().join("proj/naves.toml")).unwrap();
    open_window(&mut h);
    rebind(&mut h, "Build", Key::F9, Modifiers::NONE);
    tab(&mut h, "Map");
    h.get_by_label("Invert the zoom direction of the wheel")
        .click();
    h.run_steps(3);
    assert_eq!(
        std::fs::read(root.path().join("proj/naves.toml")).unwrap(),
        before
    );
}

#[test]
fn tabs_are_in_the_spec_s_order() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    let y = |name: &str| h.get_by_role_and_label(Role::Tab, name).rect().min.y;
    assert!(y("Keyboard") < y("Map") && y("Map") < y("External tools"));
}

#[test]
fn rows_are_grouped_by_level_in_the_stack_s_order_and_only_what_exists() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let path = settings_file(root.path());
    let app = app(root.path(), &dir)
        .with_extra_level(&FAKE_LEVEL)
        .with_preferences(path);
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    open_window(&mut h);
    let y = |label: &str| h.get_by_label(label).rect().min.y;
    assert!(y("Everywhere") < y("Buildings"));
    assert_eq!(
        h.query_all_by_label("Make a composition").count(),
        2,
        "Buildings and Objects both have one"
    );
    assert_eq!(
        h.query_all_by_label("Ramp").count(),
        1, // the key row: level 0 lists no items
        "Terrain has Shift+R for the ramp"
    );
    assert!(
        h.query_by_label("Duplicate").is_some(),
        "a placed model is duplicated with Ctrl+G"
    );
    assert!(h.query_by_label("Undo").is_some());
    assert!(h.query_by_label("Go to Terrain").is_some());
}

// ---- rebinding ----

#[test]
fn pressing_a_key_rebinds_and_saves() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), None);
    open_window(&mut h);
    choose(&mut h, "Build");
    assert!(h.query_by_label_contains("Press a key").is_some());
    h.key_press_modifiers(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::B);
    h.run_steps(3);
    assert_eq!(saved(&path).shortcuts["build"], "Ctrl+Shift+B");
    assert!(h.query_by_label("changed").is_some());
}

#[test]
fn the_new_key_works_and_the_old_one_does_not() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    rebind(&mut h, "Build", Key::F9, Modifiers::NONE);
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::CTRL, Key::B);
    h.run_steps(3);
    assert!(h.state().log.is_empty(), "the old key does nothing");
    h.key_press(Key::F9);
    h.run_steps(3);
    assert!(!h.state().log.is_empty(), "the new key builds");
}

#[test]
fn esc_cancels_a_capture() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), None);
    open_window(&mut h);
    choose(&mut h, "Build");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(is_open(&h), "the window stays");
    assert!(h.state().prefs_window.as_ref().unwrap().capturing.is_none());
    assert!(!path.exists() || saved(&path).shortcuts.is_empty());
}

#[test]
fn esc_enter_and_f1_cannot_be_changed() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    for row in [
        "Cancel and go back to Select",
        "Show all shortcuts for this level",
    ] {
        let name = format!("{row} shortcut");
        let button = h.get_by_label_contains(&name);
        assert!(button.accesskit_node().is_disabled(), "{row}");
    }
    // and no other action can take them
    choose(&mut h, "Build");
    for key in [Key::Enter, Key::F1] {
        h.key_press(key);
        h.run_steps(2);
        assert!(
            h.state().prefs_window.as_ref().unwrap().capturing.is_some(),
            "{key:?}"
        );
    }
    assert!(h.query_by_label_contains("cannot be assigned").is_some());
}

#[test]
fn tab_and_shift_tab_cannot_be_assigned() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    choose(&mut h, "Build");
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(
        h.query_by_label_contains("Tab and Shift+Tab cannot be assigned")
            .is_some()
    );
    assert!(
        h.state().prefs_window.as_ref().unwrap().capturing.is_some(),
        "it keeps listening"
    );
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(2);
    assert!(h.state().prefs_window.as_ref().unwrap().capturing.is_some());
    // Ctrl+Tab is an ordinary key
    let (bindings, _) = Bindings::new(&BTreeMap::from([(
        "build".to_string(),
        "Ctrl+Tab".to_string(),
    )]));
    assert_eq!(
        bindings
            .key_for(Action::Build, Level::Project)
            .unwrap()
            .to_string(),
        "Ctrl+Tab"
    );
}

#[test]
fn a_used_key_asks_before_replacing() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), None);
    open_window(&mut h);
    rebind(&mut h, "Build", Key::G, Modifiers::NONE);
    assert!(h.query_by_label("G is Move in every level.").is_some());
    assert!(h.query_by_role_and_label(Role::Button, "Replace").is_some());
    assert!(
        !path.exists() || saved(&path).shortcuts.is_empty(),
        "nothing changed yet"
    );
}

#[test]
fn cancel_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), None);
    open_window(&mut h);
    rebind(&mut h, "Build", Key::G, Modifiers::NONE);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(3);
    assert!(h.query_by_label("G is Move in every level.").is_none());
    assert!(!path.exists() || saved(&path).shortcuts.is_empty());
    assert_eq!(
        h.state()
            .bindings
            .key_for(Action::Build, Level::Project)
            .unwrap()
            .to_string(),
        "Ctrl+B"
    );
}

#[test]
fn replace_leaves_the_other_action_with_no_key() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), None);
    open_window(&mut h);
    rebind(&mut h, "Build", Key::H, Modifiers::NONE);
    assert!(
        h.query_by_label("H is Hide the active level in every level.")
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, "Replace").click();
    h.run_steps(3);
    let prefs = saved(&path);
    assert_eq!(prefs.shortcuts["build"], "H");
    assert_eq!(prefs.shortcuts["level.hide"], "");
    assert!(h.query_by_label_contains(", no key").is_some());
}

#[test]
fn the_same_key_in_two_levels_is_no_conflict() {
    let (bindings, _) = Bindings::new(&BTreeMap::new());
    let smooth = SHORTCUTS
        .iter()
        .find(|s| s.id == "tool.terrain.smooth")
        .unwrap();
    // R is Roads' cut and Vegetation's cut-out, and Terrain's smooth: three levels, no conflict
    let k = Binding {
        key: Key::R,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(smooth.binding, k);
    let soften = SHORTCUTS
        .iter()
        .find(|s| s.id == "tool.ground.soften")
        .unwrap();
    assert!(bindings.conflict(k, soften.id).is_none());
    let cut = SHORTCUTS
        .iter()
        .find(|s| s.id == "tool.vegetation.cut")
        .unwrap();
    let roads_k = SHORTCUTS.iter().find(|s| s.id == "tool.roads.cut").unwrap();
    assert_eq!(roads_k.binding, k);
    assert!(
        bindings.conflict(roads_k.binding, cut.id).is_none(),
        "different levels"
    );
}

#[test]
fn a_global_key_conflicts_with_every_level() {
    let (bindings, _) = Bindings::new(&BTreeMap::new());
    let q = Binding {
        key: Key::Q,
        modifiers: Modifiers::NONE,
    };
    let hit = bindings.conflict(q, "tool.terrain.smooth").unwrap();
    assert_eq!(hit.action, Action::ZoomOut);
    let own = bindings.conflict(q, "view.zoom.out");
    assert!(own.is_none(), "an action does not conflict with itself");
}

#[test]
fn reset_restores_one_and_reset_all_restores_all() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), None);
    open_window(&mut h);
    rebind(&mut h, "Build", Key::F9, Modifiers::NONE);
    rebind(&mut h, "Next problem", Key::F6, Modifiers::NONE);
    assert_eq!(saved(&path).shortcuts.len(), 2);
    h.get_all_by_role_and_label(Role::Button, "Reset")
        .next()
        .unwrap()
        .click();
    h.run_steps(3);
    assert_eq!(saved(&path).shortcuts.len(), 1);
    h.get_by_role_and_label(Role::Button, "Reset all to defaults")
        .click();
    h.run_steps(3);
    assert!(saved(&path).shortcuts.is_empty());
}

#[test]
fn search_filters_the_rows() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    assert!(h.query_by_label("Go to Terrain").is_some());
    // the search field is the last one: the project's own fields are behind the window
    let field = h.get_all_by_role(Role::TextInput).last().unwrap();
    field.focus();
    field.type_text("build");
    h.run_steps(3);
    assert!(h.query_by_label("Go to Terrain").is_none());
    assert!(h.query_by_label_contains("Build shortcut").is_some());
}

#[test]
fn tooltips_and_f1_show_the_new_key() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), None);
    open_window(&mut h);
    rebind(&mut h, "Go to Terrain", Key::F6, Modifiers::NONE);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(
        crate::gui::stack::tooltip(Level::Terrain, &h.state().bindings),
        "Go to Terrain (F6)"
    );
    h.key_press(Key::F1);
    h.run_steps(3);
    assert!(h.query_by_label("F6").is_some());
}

#[test]
fn a_new_default_reaches_a_file_that_does_not_mention_it() {
    let (bindings, notes) = Bindings::new(&BTreeMap::from([
        ("build".to_string(), "F9".to_string()),
        ("tool.from_the_future".to_string(), "Ctrl+J".to_string()),
    ]));
    assert_eq!(notes, [] as [String; 0]);
    assert_eq!(
        bindings
            .key_for(Action::Build, Level::Project)
            .unwrap()
            .to_string(),
        "F9"
    );
    assert_eq!(
        bindings
            .key_for(Action::Help, Level::Project)
            .unwrap()
            .to_string(),
        "F1"
    );
    assert_eq!(
        bindings.overrides(),
        BTreeMap::from([("build".to_string(), "F9".to_string())])
    );
}

#[test]
fn bindings_survive_text_and_back() {
    for s in SHORTCUTS {
        let text = s.binding.to_string();
        assert_eq!(Binding::parse(&text), Some(s.binding), "{text}");
    }
    assert!(Binding::parse("Ctrl+Banana").is_none());
    assert!(Binding::parse("").is_none());
    for key in Key::ALL {
        let b = Binding {
            key: *key,
            modifiers: Modifiers::CTRL,
        };
        if let Some(back) = Binding::parse(&b.to_string()) {
            assert_eq!(back, b, "{key:?}");
        }
    }
}

// ---- the Map tab ----

#[test]
fn invert_zoom_inverts_the_wheel() {
    let normal = crate::gui::viewport::zoom_factor(10.0, false);
    let inverted = crate::gui::viewport::zoom_factor(10.0, true);
    assert!(normal < 1.0 && inverted > 1.0, "{normal} {inverted}");
    assert!((normal * inverted - 1.0).abs() < 1e-12);
}

#[test]
fn fade_percent_changes_the_other_levels() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let path = settings_file(root.path());
    write_settings(
        &path,
        "[map]\nfade_percent = 25\nstart_layers = [\"too_steep_to_walk\"]\n",
    );
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(MapViewport::default()), Box::new(fake)];
    let mut h = state_harness(
        app(root.path(), &dir)
            .with_views(views)
            .with_preferences(path),
    );
    while !matches!(h.state().heightmap, HeightmapState::Ready(_)) {
        h.step();
        std::thread::yield_now();
    }
    h.state_mut().views.switch();
    h.run_steps(3);
    let layers = handle.borrow().layers.clone();
    assert_eq!(layers.len(), 1);
    assert!((layers[0].opacity - 0.25).abs() < 1e-6, "{layers:?}");
}

#[test]
fn start_layers_are_used_when_a_project_opens() {
    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(
        root.path(),
        Some("[map]\nstart_base = \"slope\"\nstart_layers = [\"too_steep_to_walk\"]\n"),
    );
    assert_eq!(h.state().panel.base, naves_core::render::Overlay::Slope);
    assert!(h.state().panel.on.contains(&MapLayer::TooSteepToWalk));
}

#[test]
fn a_start_layer_that_does_not_exist_is_ignored() {
    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(
        root.path(),
        Some("[map]\nstart_base = \"nonsense\"\nstart_layers = [\"no_such_layer\"]\n"),
    );
    assert_eq!(h.state().panel.base, naves_core::render::Overlay::Hillshade);
    assert!(h.state().panel.on.is_empty());
}

#[test]
fn the_zoom_factor_follows_the_scale() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), Some("[map]\ninterface_scale = 1.5\n"));
    h.run_steps(2);
    assert!((h.ctx.zoom_factor() - 1.5).abs() < 1e-6);
    assert!(path.exists());
}

#[test]
fn unfolding_without_animation_sets_the_animation_time_to_zero() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), Some("[map]\nno_unfold_animation = true\n"));
    h.run_steps(2);
    assert!(h.ctx.global_style().animation_time.abs() < 1e-9);
}

// ---- the file ----

#[test]
fn a_damaged_file_shows_its_error_and_is_not_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), Some("this is [not toml"));
    open_window(&mut h);
    assert!(h.query_by_label_contains("settings.toml").is_some());
    assert!(
        h.query_by_label_contains("not saved").is_some()
            || h.query_by_label_contains("Not saved").is_some()
    );
    rebind(&mut h, "Build", Key::F9, Modifiers::NONE);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is [not toml");
    assert_eq!(
        h.state()
            .bindings
            .key_for(Action::Build, Level::Project)
            .unwrap()
            .to_string(),
        "F9",
        "the change holds for the session"
    );
}

#[test]
fn a_bad_key_name_keeps_the_default_and_says_so() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), Some("[shortcuts]\nbuild = \"Ctrl+Banana\"\n"));
    open_window(&mut h);
    assert_eq!(
        h.state()
            .bindings
            .key_for(Action::Build, Level::Project)
            .unwrap()
            .to_string(),
        "Ctrl+B"
    );
    assert!(h.query_by_label_contains("Ctrl+Banana").is_some());
}

#[test]
fn a_duplicate_in_the_file_is_shown() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), Some("[shortcuts]\nhelp = \"Ctrl+B\"\n"));
    open_window(&mut h);
    assert!(h.query_by_label_contains("Ctrl+B is used for").is_some());
}

#[test]
fn an_unwritable_file_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), Some("[map]\nfade_percent = 30\n"));
    open_window(&mut h);
    let folder = path.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    rebind(&mut h, "Build", Key::F9, Modifiers::NONE);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root_user = std::fs::read_to_string("/proc/self/status")
        .is_ok_and(|s| s.lines().any(|l| l.starts_with("Uid:\t0\t")));
    if !root_user {
        assert!(h.query_by_label_contains("Not saved:").is_some());
    }
}

#[test]
fn tests_never_touch_the_user_s_file() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until_settled(&mut h);
    assert!(h.state().prefs_path.is_none());
    open_window(&mut h);
    rebind(&mut h, "Build", Key::F9, Modifiers::NONE);
    assert!(!root.path().join("config").exists());
}

// ---- external tools ----

fn fake_origins(_: &ToolPaths) -> Vec<ToolOrigin> {
    let row = |tool, path: Option<&str>, from| ToolOrigin {
        tool,
        path: path.map(PathBuf::from),
        from,
    };
    vec![
        row("Steam", Some("/opt/steam"), Origin::Settings),
        row("DayZ Tools", Some("/steam/DayZ Tools"), Origin::Environment),
        row("DayZ", None, Origin::Missing),
        row("DayZ Server", None, Origin::Missing),
        row("Proton", Some("/steam/proton"), Origin::Found),
    ]
}

#[test]
fn external_tools_show_the_origin() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let app = app(root.path(), &dir)
        .with_preferences(settings_file(root.path()))
        .with_tool_origins(fake_origins);
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    open_window(&mut h);
    tab(&mut h, "External tools");
    assert!(h.query_by_label_contains("/opt/steam").is_some());
    assert_eq!(h.query_all_by_label("From the settings").count(), 1);
    assert_eq!(
        h.query_all_by_label("From an environment variable").count(),
        1
    );
    assert_eq!(h.query_all_by_label("Found by searching").count(), 1);
    assert_eq!(h.query_all_by_label("Not found").count(), 2);
    assert!(
        h.query_by_label("dayzmake").is_none(),
        "no program of that name is needed any more"
    );
    assert!(
        h.query_by_label("DayZ Server").is_some(),
        "a build needs the server too"
    );
}

#[test]
fn changing_a_path_is_used_by_the_next_build() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let fakes = naves_export::testing::FakeEnv::new(&root.path().join("fake")).unwrap();
    let path = settings_file(root.path());
    write_settings(
        &path,
        &format!("[tools]\ndayz_server = {:?}\n", fakes.server),
    );
    let reread = path.clone();
    let locate = Box::new(move || {
        let prefs = Preferences::load(&reread).map_err(|e| e.to_string())?;
        naves_export::tools::locate_preferring_with(&prefs.tools, &|_| None, None)
            .map_err(|e| e.to_string())
    });
    let app = NavesApp::open(&dir, locate)
        .unwrap()
        .with_preferences(path.clone())
        .with_tool_origins(fake_origins);
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    open_window(&mut h);
    tab(&mut h, "External tools");
    // without the Steam folder a build cannot start
    // the Steam path is the first of the five fields of the tab, the last in the tree are the tab's
    let fields: Vec<_> = h.get_all_by_role(Role::TextInput).collect();
    let field = &fields[fields.len() - 5];
    field.focus();
    field.type_text(fakes.steam.to_str().unwrap());
    h.run_steps(4);
    assert_eq!(
        saved(&path).tools.steam_root.as_deref(),
        Some(fakes.steam.as_path())
    );
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::CTRL, Key::B);
    let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
    while h.query_by_label_contains("Mod: ").is_none() && std::time::Instant::now() < deadline {
        h.step();
        std::thread::yield_now();
    }
    // the log is in the Build tab
    assert!(h.query_by_label_contains("Mod: ").is_some());
}

/// The Agent tab of an app with the connection on or off.
fn agent_tab_open(root: &Path, on: bool) -> (Harness<'static, NavesApp>, PathBuf) {
    let (mut h, path) = started(root, None);
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, on);
    open_window(&mut h);
    tab(&mut h, "Agent");
    (h, path)
}

#[test]
fn the_agent_tab_switches_the_endpoint() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = agent_tab_open(root.path(), true);
    assert!(h.state().agent.is_some());
    h.get_by_role_and_label(Role::CheckBox, "Let agents use the editor")
        .click();
    h.run_steps(3);
    assert!(h.state().agent.is_none() && h.state().agent_calls.is_none());
    assert!(!saved(&path).agent.editor_access);
    h.get_by_role_and_label(Role::CheckBox, "Let agents use the editor")
        .click();
    h.run_steps(3);
    assert!(h.state().agent.is_some() && h.state().agent_calls.is_some());
    assert!(saved(&path).agent.editor_access);
}

#[test]
fn the_agent_tab_says_the_state_in_words() {
    let root = tempfile::tempdir().unwrap();
    let (h, _) = agent_tab_open(root.path(), true);
    h.get_by_label_contains("On: programs you run can use this window.");
    assert!(h.query_by_label_contains("Switch it on").is_none());

    let root = tempfile::tempdir().unwrap();
    let (h, _) = agent_tab_open(root.path(), false);
    h.get_by_label_contains("Off: no client can reach this window.");
    assert!(h.query_by_label_contains("Switch it on to copy").is_none());

    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = agent_tab_open(root.path(), true);
    h.state_mut().agent = None;
    h.state_mut().agent_error = Some("Permission denied".to_string());
    h.run_steps(3);
    h.get_by_label_contains(
        "Could not open the connection: Permission denied. Agents cannot use this window.",
    );
}

#[test]
fn the_agent_tab_says_when_the_connection_stopped() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = agent_tab_open(root.path(), true);
    h.state().agent.as_ref().unwrap().stop_serving();
    let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
    while !h.state().agent.as_ref().unwrap().stopped() {
        assert!(std::time::Instant::now() < deadline, "the task did not end");
        std::thread::yield_now();
    }
    h.run_steps(3);
    h.get_by_label_contains("The connection stopped. Switch it off and on to open it again.");
    assert!(h.query_by_label_contains("On: ").is_none());
    // adding agents needs no connection: the section stays
    h.get_by_label("Use Náves from an agent you start yourself");
    h.get_by_role_and_label(Role::Button, "Copy connection");
    assert!(
        h.query_by_label_contains("Agents can be added now")
            .is_none()
    );
    // off and on opens it again
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    h.state_mut().set_agent_access(&ctx, true);
    h.run_steps(3);
    h.get_by_label_contains("On: programs you run can use this window.");
}

#[test]
fn a_damaged_settings_file_keeps_agents_off() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), Some("this is [not toml"));
    // the defaults would switch it on
    assert!(h.state().prefs.agent.editor_access);
    assert!(!h.state().agent_wanted());
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, true);
    assert!(h.state().agent.is_none() && h.state().agent_calls.is_none());
    open_window(&mut h);
    tab(&mut h, "Agent");
    h.get_by_label_contains("Off: the settings file is damaged, so agents stay off.");

    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(root.path(), None);
    assert!(h.state().agent_wanted());
}

/// The Agent tab with the agent CLIs looked up in `bin` only.
fn agent_tab_with_clis(root: &Path, bin: &Path, on: bool) -> Harness<'static, NavesApp> {
    let dir = project(root);
    let path = settings_file(root);
    let app = app(root, &dir).with_preferences(path).with_search_path(bin);
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, on);
    open_window(&mut h);
    tab(&mut h, "Agent");
    h
}

/// A fake agent CLI: appends its arguments to `args.log` and exits with `code`, writing `stderr`. With a `fifo` it
/// first waits (in its `mcp add` call) until something is written to it.
#[cfg(unix)]
fn fake_cli(bin: &Path, name: &str, code: i32, stderr: &str, fifo: Option<&Path>) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let wait = fifo.map_or_else(String::new, |f| {
        format!("if [ \"$2\" = add ]; then read x < '{}'; fi\n", f.display())
    });
    let log = bin.join("args.log");
    let script = format!(
        "#!/bin/sh\n[ -n \"$FAKE_PROBE\" ] && exit 0\n{wait}\
         for a in \"$@\"; do printf '%s ' \"$a\"; done >> '{}'\necho >> '{}'\n\
         echo '{stderr}' >&2\nexit {code}\n",
        log.display(),
        log.display()
    );
    let path = bin.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // while another thread forks, the script can still be open for writing in the child and `exec` fails with
    // "text file busy" (os error 26); the probe ends at once
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let probe = std::process::Command::new(&path)
            .env("FAKE_PROBE", "1")
            .status();
        match probe {
            Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                std::thread::yield_now();
            }
            other => break assert!(other.unwrap().success()),
        }
    }
    path
}

/// Steps until `label` is on screen.
fn wait_for_label(h: &mut Harness<'_, NavesApp>, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while h.query_by_label_contains(label).is_none() {
        assert!(Instant::now() < deadline, "no {label:?}");
        h.step();
        std::thread::yield_now();
    }
}

#[test]
fn missing_clis_have_no_button() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let h = agent_tab_with_clis(root.path(), bin.path(), true);
    h.get_by_label("Use Náves from an agent you start yourself");
    assert_eq!(h.query_all_by_label("Not installed").count(), 5);
    for name in [
        "Claude Code",
        "Codex",
        "Gemini CLI",
        "Mistral Vibe",
        "OpenCode",
    ] {
        h.get_by_label(name);
    }
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Add").count(),
        0
    );
}

#[cfg(unix)]
#[test]
fn installed_agents_come_first_with_a_button() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    fake_cli(bin.path(), "vibe", 0, "", None);
    let h = agent_tab_with_clis(root.path(), bin.path(), true);
    assert_eq!(h.query_all_by_label("Not installed").count(), 4);
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Add").count(),
        1
    );
    let y = |label: &str| h.get_by_label(label).rect().top();
    assert!(y("Mistral Vibe") < y("Claude Code"));
    assert!(y("Claude Code") < y("Codex") && y("Codex") < y("OpenCode"));
}

#[cfg(unix)]
#[test]
fn the_row_says_the_result() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    fake_cli(bin.path(), "claude", 0, "", None);
    let mut h = agent_tab_with_clis(root.path(), bin.path(), true);
    h.get_by_role_and_label(Role::Button, "Add").click();
    wait_for_label(&mut h, "In your user settings.");
    h.get_by_role_and_label(Role::Button, "Add again");
    // the commands ran: remove, then add
    let log = std::fs::read_to_string(bin.path().join("args.log")).unwrap();
    assert_eq!(log.lines().count(), 2, "{log}");
    // another tab resets nothing of the result
    tab(&mut h, "Map");
    tab(&mut h, "Agent");
    h.get_by_label("✓ In your user settings.");
}

#[cfg(unix)]
#[test]
fn a_failed_add_is_said_in_its_row() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    fake_cli(bin.path(), "opencode", 1, "unknown flag --global", None);
    let mut h = agent_tab_with_clis(root.path(), bin.path(), true);
    h.get_by_role_and_label(Role::Button, "Add").click();
    wait_for_label(
        &mut h,
        "opencode stopped with code 1: unknown flag --global",
    );
    h.get_by_role_and_label(Role::Button, "Add");
    assert!(
        h.query_by_label_contains("In your user settings.")
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn the_button_waits_while_the_command_runs() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let fifo = bin.path().join("fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    fake_cli(bin.path(), "claude", 0, "", Some(&fifo));
    let mut h = agent_tab_with_clis(root.path(), bin.path(), true);
    h.get_by_role_and_label(Role::Button, "Add").click();
    h.run_steps(3);
    let button = h.get_by_role_and_label(Role::Button, "Adding…");
    assert!(button.accesskit_node().is_disabled());
    assert!(
        h.query_by_label_contains("In your user settings.")
            .is_none()
    );
    // the add waits for this write (the remove before it does not)
    std::fs::write(&fifo, "go\n").unwrap();
    wait_for_label(&mut h, "In your user settings.");
}

#[test]
fn access_off_says_agents_can_still_be_added() {
    let line = "Agents can be added now; they reach the editor once you switch it on.";
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let h = agent_tab_with_clis(root.path(), bin.path(), false);
    h.get_by_label(line);
    h.get_by_label("Use Náves from an agent you start yourself");
    h.get_by_role_and_label(Role::Button, "Copy connection");

    let root = tempfile::tempdir().unwrap();
    let h = agent_tab_with_clis(root.path(), bin.path(), true);
    assert!(h.query_by_label(line).is_none());
}

#[test]
fn copy_connection_holds_no_password_and_says_where_it_goes() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let mut h = agent_tab_with_clis(root.path(), bin.path(), true);
    h.get_by_label("Other clients");
    h.get_by_label("Paste it into the client's user settings.");
    h.get_by_label_contains("This adds naves mcp --attach to the agent's own settings.");
    assert!(h.query_by_label_contains("It holds a password").is_none());
    assert!(h.query_by_label_contains("private socket").is_none());
    assert!(h.query_by_label_contains("NAVES_MCP_TOKEN").is_none());
    h.get_by_role_and_label(Role::Button, "Copy connection")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Copied");
    // another tab resets it
    tab(&mut h, "Map");
    tab(&mut h, "Agent");
    h.get_by_role_and_label(Role::Button, "Copy connection");
}

#[test]
fn every_text_of_the_agent_tab_fits_the_window() {
    for state in 0..3 {
        let root = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            fake_cli(
                bin.path(),
                "claude",
                1,
                &"a very long reason ".repeat(12),
                None,
            );
            fake_cli(bin.path(), "vibe", 0, "", None);
        }
        let mut h = agent_tab_with_clis(root.path(), bin.path(), state != 1);
        #[cfg(unix)]
        if state == 0 {
            let add = h
                .query_all_by_role_and_label(Role::Button, "Add")
                .next()
                .unwrap();
            add.click();
            wait_for_label(&mut h, "claude stopped with code 1");
            h.run_steps(3);
        }
        if state == 2 {
            h.state_mut().agent = None;
            h.state_mut().agent_error = Some("Permission denied".to_string());
            h.run_steps(3);
        }
        let left = h
            .get_by_label_contains("These apply to every project")
            .rect()
            .left();
        let (left, edge) = (f64::from(left), f64::from(left) + 640.0);
        let mut seen = 0;
        // only what the window itself holds: the map keeps its own buttons behind it
        for node in h.get_by_role(Role::Dialog).query_all_by_label_contains("") {
            let Some(rect) = node.accesskit_node().bounding_box() else {
                continue;
            };
            let (x0, x1) = (rect.x0, rect.x1);
            if x0 < left || x0 >= edge {
                continue;
            }
            assert!(
                x1 <= edge + 1.0,
                "state {state}: {:?} reaches {x1} of {edge}",
                node.accesskit_node().label(),
            );
            seen += 1;
        }
        assert!(seen > 5, "state {state}: the tab shows something");
    }
}

// ---- the agents the chat starts ----

/// The settings of an install with these agents set up, and `use` naming one of them.
fn agent_settings(agents: &[(&str, &str, &str, &[&str])], use_agent: Option<&str>) -> String {
    let mut text = String::from("[agent]\n");
    if let Some(id) = use_agent {
        let _ = writeln!(text, "use = {id:?}");
    }
    for (id, name, command, args) in agents {
        let quoted: Vec<String> = args.iter().map(|a| format!("{a:?}")).collect();
        let _ = write!(
            text,
            "\n[[agent.agents]]\nid = {id:?}\nname = {name:?}\ncommand = {command:?}\nargs = [{}]\n",
            quoted.join(", ")
        );
    }
    text
}

/// The Agent tab of an install whose settings are `text`; every agent program is looked up in the empty `bin`, so
/// that the presets are "not installed" whatever this machine has.
fn agent_section(
    root: &Path,
    text: Option<&str>,
    bin: &Path,
) -> (Harness<'static, NavesApp>, PathBuf) {
    let dir = project(root);
    let path = settings_file(root);
    if let Some(text) = text {
        write_settings(&path, text);
    }
    let app = app(root, &dir)
        .with_preferences(path.clone())
        .with_search_path(bin);
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, true);
    open_window(&mut h);
    tab(&mut h, "Agent");
    (h, path)
}

/// Opens the **Add** menu of the section: the last combo box of the tree, behind the project form's own.
fn open_add_menu(h: &mut Harness<'_, NavesApp>) {
    h.get_all_by_role(Role::ComboBox).last().unwrap().click();
}

/// Clicks the entry of the open **Add** menu that says `name`: the entries are buttons, while the list of the agents
/// you start yourself has labels with the same names.
fn choose_preset(h: &mut Harness<'_, NavesApp>, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
}

/// The example binary of the fake ACP agent, built by `cargo test --all-targets` next to the test executable.
fn fake_acp_agent() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = format!("fake_acp_agent{}", std::env::consts::EXE_SUFFIX);
    let path = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join(name);
    assert!(
        path.exists(),
        "{} is missing; run `cargo build --examples`",
        path.display()
    );
    path
}

#[test]
fn the_section_comes_first_on_the_agent_tab() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (h, _) = agent_section(root.path(), None, bin.path());
    let y = |label: &str| h.get_by_label(label).rect().top();
    assert!(y("Agents for the chat") < y("Let agents use the editor"));
    assert!(
        y("Agents for the chat") < y("Use Náves from an agent you start yourself"),
        "the agents of the chat come before the ones you start yourself"
    );
}

#[test]
fn a_fresh_install_has_no_agent() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (h, path) = agent_section(root.path(), None, bin.path());
    h.get_by_label("No agent yet. Add one to talk to it in the chat panel.");
    let prefs = if path.exists() {
        saved(&path)
    } else {
        Preferences::default()
    };
    assert_eq!(prefs.agent.agents, [] as [AgentCommand; 0]);
    assert!(prefs.agent.use_agent.is_none(), "nothing is started");
    assert!(h.state().agent_client.is_none(), "no agent runs");
}

#[test]
fn adding_a_preset_fills_the_row() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (mut h, path) = agent_section(root.path(), None, bin.path());
    open_add_menu(&mut h);
    h.run_steps(4);
    choose_preset(&mut h, "Codex");
    h.run_steps(4);
    let prefs = saved(&path);
    assert_eq!(prefs.agent.agents.len(), 1);
    let agent = &prefs.agent.agents[0];
    assert_eq!((agent.id.as_str(), agent.name.as_str()), ("codex", "Codex"));
    assert_eq!(agent.command, PathBuf::from("codex-acp"));
    assert_eq!(agent.args, [] as [String; 0]);
    assert_eq!(prefs.agent.use_agent.as_deref(), Some("codex"));
    // the row is on screen, unfolded, with the program it starts
    h.get_by_role_and_label(Role::RadioButton, "Use Codex");
    h.get_by_label("Command of Codex");
}

#[test]
fn adding_a_preset_with_an_argument_keeps_it_whole() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (mut h, path) = agent_section(root.path(), None, bin.path());
    open_add_menu(&mut h);
    h.run_steps(4);
    choose_preset(&mut h, "Gemini CLI");
    h.run_steps(4);
    let prefs = saved(&path);
    let agent = &prefs.agent.agents[0];
    assert_eq!(agent.command, PathBuf::from("gemini"));
    assert_eq!(agent.args, ["--acp"]);
}

#[test]
fn a_bad_row_is_not_saved() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let text = agent_settings(
        &[("claude", "Claude Agent", "claude-agent-acp", &[])],
        Some("claude"),
    );
    let (mut h, path) = agent_section(root.path(), Some(&text), bin.path());
    // the fields of the row unfold on "Change"
    h.get_by_role_and_label(Role::Button, "Change Claude Agent")
        .click();
    h.run_steps(3);
    h.get_by_label("Command of Claude Agent").focus();
    h.run_steps(2);
    // every character but the last one, and the field keeps the keyboard while the sentence comes and goes
    for _ in 0..24 {
        h.key_press(Key::Backspace);
        h.run_steps(1);
    }
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("The command of the agent is empty")
            .is_some(),
        "the row says what to fix"
    );
    let saved_now = saved(&path);
    assert_eq!(saved_now.agent.agents.len(), 1, "the row stays in the file");
    assert!(
        !saved_now.agent.agents[0].command.as_os_str().is_empty(),
        "an empty command is never written: the chat would start nothing"
    );
    assert_eq!(saved_now.agent.use_agent.as_deref(), Some("claude"));
}

#[test]
fn an_empty_argument_row_is_not_saved() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let text = agent_settings(
        &[("claude", "Claude Agent", "claude-agent-acp", &["--acp"])],
        Some("claude"),
    );
    let (mut h, path) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::Button, "Change Claude Agent")
        .click();
    h.run_steps(3);
    // one row is left empty, the next holds only spaces: neither is passed on
    h.get_by_role_and_label(Role::Button, "Add argument")
        .click();
    h.run_steps(3);
    let spaces = h.get_by_label("Argument 2 of Claude Agent");
    spaces.focus();
    spaces.type_text("   ");
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Add argument")
        .click();
    h.run_steps(3);
    assert_eq!(
        saved(&path).agent.agents[0].args,
        ["--acp"],
        "only the argument that says something is passed to the program"
    );
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        !written.contains("\"\""),
        "an empty argument is never written: {written}"
    );
}

#[test]
fn an_argument_keeps_the_spaces_around_its_text() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let text = agent_settings(
        &[(
            "claude",
            "Claude Agent",
            "claude-agent-acp",
            &[" --x ", "a b"],
        )],
        Some("claude"),
    );
    let (mut h, path) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::Button, "Change Claude Agent")
        .click();
    h.run_steps(3);
    // an argument is taken whole, spaces included: what the window writes says what the file said
    h.get_by_role_and_label(Role::Button, "Add argument")
        .click();
    h.run_steps(3);
    assert_eq!(
        saved(&path).agent.agents[0].args,
        [" --x ", "a b"],
        "only a blank argument is dropped, the rest stays as it is"
    );
}

#[test]
fn the_remembered_values_of_a_row_survive_an_edit() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let mut text = agent_settings(
        &[("claude", "Claude Agent", "claude-agent-acp", &[])],
        Some("claude"),
    );
    text.push_str(
        "[agent.agents.chosen]\nmodel = \"claude-opus-5-5\"\n\n[[agent.agents.models]]\n\
         value = \"claude-opus-5-5\"\nname = \"Opus 5.5\"\n",
    );
    let (mut h, path) = agent_section(root.path(), Some(&text), bin.path());
    // the row has no field for what the chat remembers, and editing the row does not drop it
    h.get_by_role_and_label(Role::Button, "Change Claude Agent")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Add argument")
        .click();
    h.run_steps(3);
    let argument = h.get_by_label("Argument 1 of Claude Agent");
    argument.focus();
    h.run_steps(2);
    let argument = h.get_by_label("Argument 1 of Claude Agent");
    argument.type_text("--acp");
    h.run_steps(4);
    let agent = &saved(&path).agent.agents[0];
    assert_eq!(agent.args, ["--acp"]);
    assert_eq!(agent.chosen.len(), 1, "the remembered setting is kept");
    assert_eq!(agent.models[0].name, "Opus 5.5");
}

#[test]
fn a_new_row_without_a_command_is_not_saved() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (mut h, path) = agent_section(root.path(), None, bin.path());
    let before = std::fs::read(&path).unwrap();
    open_add_menu(&mut h);
    h.run_steps(4);
    choose_preset(&mut h, "Other program…");
    h.run_steps(4);
    assert!(
        h.query_by_label_contains("The command of the agent is empty")
            .is_some(),
        "the new row says what it needs"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "nothing is saved while a row does not pass"
    );
    assert!(
        h.get_by_role_and_label(Role::Button, "Test Another agent")
            .accesskit_node()
            .is_disabled(),
        "a row without a command cannot be tested"
    );
}

#[test]
fn a_long_row_stays_inside_the_window() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let long = "/home/someone/.local/share/npm-global/lib/node_modules/@agentclientprotocol/claude-agent-acp/bin/claude-agent-acp";
    let text = agent_settings(
        &[(
            "claude",
            "Claude Agent with a long name",
            long,
            &[
                "--acp",
                "--a-long-argument-whose-text-would-reach-past-the-window",
            ],
        )],
        Some("claude"),
    );
    let (mut h, _) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::Button, "Change Claude Agent with a long name")
        .click();
    h.run_steps(3);
    let left = h
        .get_by_label_contains("These apply to every project")
        .rect()
        .left();
    let (left, edge) = (f64::from(left), f64::from(left) + 640.0);
    let mut seen = 0;
    // only what the window itself holds: the map keeps its own buttons behind it
    for node in h.get_by_role(Role::Dialog).query_all_by_label_contains("") {
        let Some(rect) = node.accesskit_node().bounding_box() else {
            continue;
        };
        let (x0, x1) = (rect.x0, rect.x1);
        if x0 < left || x0 >= edge {
            continue;
        }
        assert!(
            x1 <= edge + 1.0,
            "{:?} reaches {x1} of {edge}",
            node.accesskit_node().label(),
        );
        seen += 1;
    }
    assert!(seen > 5, "the tab shows something");
}

#[test]
fn use_picks_the_agent_of_the_chat() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let text = agent_settings(
        &[
            ("claude", "Claude Agent", "claude-agent-acp", &[]),
            ("codex", "Codex", "codex-acp", &[]),
        ],
        Some("claude"),
    );
    let (mut h, path) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::RadioButton, "Use Codex")
        .click();
    h.run_steps(3);
    assert_eq!(saved(&path).agent.use_agent.as_deref(), Some("codex"));
    h.get_by_role_and_label(Role::RadioButton, "Use Claude Agent");
}

#[test]
fn removing_the_agent_the_chat_uses_picks_none() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let text = agent_settings(
        &[("claude", "Claude Agent", "claude-agent-acp", &[])],
        Some("claude"),
    );
    let (mut h, path) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::Button, "Remove Claude Agent")
        .click();
    h.run_steps(3);
    let prefs = saved(&path);
    assert_eq!(prefs.agent.agents, [] as [AgentCommand; 0]);
    assert!(prefs.agent.use_agent.is_none(), "nothing is started");
    h.get_by_label("No agent yet. Add one to talk to it in the chat panel.");
}

#[test]
fn test_shows_the_answer() {
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let program = fake_acp_agent();
    let text = agent_settings(
        &[("fake", "Fake", program.to_str().unwrap(), &[])],
        Some("fake"),
    );
    let (mut h, _) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::Button, "Test Fake").click();
    wait_for_label(&mut h, "✓ fake-acp-agent 1.2.3");

    // a program that is not there says so, with the sign and the words
    let text = agent_settings(&[("none", "None", "no-such-agent", &[])], Some("none"));
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = agent_section(root.path(), Some(&text), bin.path());
    h.get_by_role_and_label(Role::Button, "Test None").click();
    wait_for_label(
        &mut h,
        "▲ Cannot start no-such-agent: the program was not found. Set its path in Settings → Agent.",
    );
}

#[test]
fn the_settings_signs_are_in_the_font() {
    // egui_kittest panics on a sign the editor's fonts do not have: check the ones this tab draws. The plan draws
    // the argument's remove as ✕, which no font of the editor has (it is checked here and is not); × says the same
    // and is drawn.
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let (h, _) = agent_section(root.path(), None, bin.path());
    let font = egui::FontId::proportional(14.0);
    for sign in ["✓", "▲", "×"] {
        assert!(
            h.ctx.fonts_mut(|f| f.has_glyphs(&font, sign)),
            "{sign:?} is not drawn"
        );
    }
}
