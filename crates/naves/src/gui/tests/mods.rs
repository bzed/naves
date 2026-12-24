// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Mods section of the project settings, with synthetic Steam libraries and mods folders.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::edits::objects::ObjectEdits;
use naves_core::prefs::{Preferences, ThemeChoice};
use naves_core::project::{ModRef, Project};

use super::edit::wait_for_the_session;
use super::models::{model, pack, wait_for_the_models, write_game};
use super::*;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::worker::{LoadModels, ModelsError};

/// A Steam library with the Workshop items `(id, name)`, each with one model `item<id>.p3d`.
fn library(root: &Path, items: &[(u64, &str)]) -> PathBuf {
    let library = root.join("lib");
    let steamapps = library.join("steamapps");
    let content = steamapps.join("workshop/content/221100");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::write(
        steamapps.join("appmanifest_221100.acf"),
        "\"AppState\"\n{\n}\n",
    )
    .unwrap();
    for (id, name) in items {
        let dir = content.join(id.to_string());
        let file = format!("item{id}.p3d");
        pack(
            &dir,
            "addons/content.pbo",
            &format!("Item{id}"),
            &[(&file, model([0.0; 3], [2.0, 1.0, 3.0]))],
        );
        std::fs::write(dir.join("meta.cpp"), format!("name = \"{name}\";\n")).unwrap();
    }
    library
}

fn workshop(id: u64, name: &str) -> ModRef {
    ModRef {
        workshop_id: Some(id),
        name: name.to_string(),
        folder: None,
    }
}

/// The app on a project with `mods`, the game of [`write_game`] and the Steam library `library`.
fn open(root: &Path, mods: Vec<ModRef>, library: PathBuf) -> NavesApp {
    let dir = project(root);
    let mut p = Project::load(&dir).unwrap();
    p.mods = mods;
    p.save(&dir).unwrap();
    open_dir(root, &dir, library)
}

fn open_dir(root: &Path, dir: &Path, library: PathBuf) -> NavesApp {
    let env = FakeEnv::new(&root.join("fake")).unwrap();
    let tools = env.tools();
    let game = &tools.binarize.dayz;
    std::fs::remove_dir_all(game).unwrap();
    write_game(game);
    NavesApp::open(dir, Box::new(move || Ok(tools.clone())))
        .unwrap()
        .with_mod_libraries(Box::new(move |_| vec![library.clone()]))
}

/// A window so tall that the whole left panel is in view.
fn settled(app: NavesApp) -> Harness<'static, NavesApp> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| crate::gui::theme::apply_theme(ctx, ThemeChoice::Dark))
        .with_size((1180.0, 2000.0))
        .build_ui_state(
            |ui, app: &mut NavesApp| {
                app.tick();
                app.show(ui);
            },
            app,
        );
    step_until_settled(&mut h);
    h.run_steps(3);
    h
}

/// The level of the project settings, where the Mods section is.
fn on_project(app: NavesApp) -> Harness<'static, NavesApp> {
    let mut h = settled(app);
    h.key_press(egui::Key::Num0);
    h.run_steps(3);
    h
}

fn saved(h: &Harness<'_, NavesApp>) -> Vec<ModRef> {
    Project::load(h.state().form.dir()).unwrap().mods
}

fn category_names(app: &NavesApp) -> Vec<String> {
    app.browser
        .catalog()
        .unwrap()
        .models()
        .iter()
        .map(|m| crate::gui::models::category_name(&m.category))
        .collect()
}

/// Clicks `label` and waits for what it starts.
fn click(h: &mut Harness<'_, NavesApp>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(2);
    step_until_settled(h);
    step_until(h, |h| !h.state().listing_mods());
    h.run_steps(3);
}

#[test]
fn a_chosen_mod_gives_the_browser_its_models() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[(42, "Answer")]);
    let mut app = open(root.path(), vec![workshop(42, "Answer")], lib);
    wait_for_the_models(&mut app);
    assert!(category_names(&app).contains(&"Answer".to_string()));
    let h = on_project(app);
    assert!(h.query_by_label("Answer").is_some());
    assert!(h.query_by_label("Workshop 42").is_some());
}

#[test]
fn a_mod_is_added_from_the_installed_list_and_removed_again() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[(42, "Answer"), (43, "Other one")]);
    let mut h = on_project(open(root.path(), Vec::new(), lib));
    assert!(h.query_by_label_contains("No mods").is_some());
    click(&mut h, "Add mod");
    step_until(&mut h, |h| h.query_by_label("Add Answer").is_some());
    click(&mut h, "Add Answer");
    assert_eq!(saved(&h), [workshop(42, "Answer")]);
    assert!(category_names(h.state()).contains(&"Answer".to_string()));
    assert!(h.query_by_label("Answer is added").is_some());
    click(&mut h, "Remove Answer");
    assert_eq!(saved(&h), []);
    assert!(!category_names(h.state()).contains(&"Answer".to_string()));
}

#[test]
fn the_search_narrows_the_installed_list() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[(42, "Answer"), (43, "Other one")]);
    let mut h = on_project(open(root.path(), Vec::new(), lib));
    click(&mut h, "Add mod");
    step_until(&mut h, |h| h.query_by_label("Add Answer").is_some());
    h.get_by_label("Search by name or Workshop id").focus();
    h.run_steps(2);
    h.get_by_label("Search by name or Workshop id")
        .type_text("43");
    h.run_steps(3);
    assert!(h.query_by_label("Add Other one").is_some());
    assert!(h.query_by_label("Add Answer").is_none());
}

#[test]
fn the_load_order_can_be_changed() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[(42, "Answer"), (43, "Other one")]);
    let mods = vec![workshop(42, "Answer"), workshop(43, "Other one")];
    let mut h = on_project(open(root.path(), mods, lib));
    click(&mut h, "Move Other one up");
    assert_eq!(
        saved(&h),
        [workshop(43, "Other one"), workshop(42, "Answer")]
    );
    click(&mut h, "Move Other one down");
    assert_eq!(
        saved(&h),
        [workshop(42, "Answer"), workshop(43, "Other one")]
    );
}

#[test]
fn a_folder_of_the_mods_folder_can_be_added() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let local = root.path().join("local");
    pack(
        &local.join("@Tents"),
        "addons/content.pbo",
        "Tents",
        &[("tent.p3d", model([0.0; 3], [3.0, 2.0, 4.0]))],
    );
    let settings = root.path().join("settings.toml");
    let mut prefs = Preferences::default();
    prefs.models.mods_path = Some(local);
    prefs.save(&settings).unwrap();
    let app = open(root.path(), Vec::new(), lib).with_preferences(settings);
    let mut h = on_project(app);
    click(&mut h, "Add mod");
    step_until(&mut h, |h| h.query_by_label("Add @Tents").is_some());
    click(&mut h, "Add @Tents");
    assert_eq!(
        saved(&h),
        [ModRef {
            workshop_id: None,
            name: "@Tents".into(),
            folder: Some("@Tents".into()),
        }]
    );
    assert!(category_names(h.state()).contains(&"@Tents".to_string()));
}

#[test]
fn a_missing_mod_opens_is_listed_and_is_a_problem() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let dir = project(root.path());
    let mut p = Project::load(&dir).unwrap();
    p.mods = vec![workshop(99, "Castle")];
    p.save(&dir).unwrap();
    // two objects of a model nothing has, and one the game has
    let mut edits = ObjectEdits::default();
    for (id, at, model) in [
        (1, (47.55, 12.975), "castle\\wall.p3d"),
        (2, (47.5501, 12.9751), "castle\\wall.p3d"),
        (
            3,
            (47.5502, 12.9752),
            "dz\\structures\\residential\\house.p3d",
        ),
    ] {
        edits.models.push(super::models::placed(id, at, model));
    }
    edits.next_id = 4;
    edits.save(&dir).unwrap();
    let before = std::fs::read(dir.join("edits/objects.toml")).unwrap();
    let mut app = open_dir(root.path(), &dir, lib);
    wait_for_the_session(&mut app);
    let h = on_project(app);

    assert!(
        h.query_by_label("▲ Missing: not subscribed or downloaded")
            .is_some()
    );
    assert!(h.query_by_label("Open in the Workshop").is_some());
    let rows: Vec<&str> = h
        .state()
        .problems
        .rows
        .iter()
        .map(|p| p.message.as_str())
        .collect();
    assert!(
        rows.iter()
            .any(|m| m.contains("Castle") && m.contains("id=99")),
        "{rows:?}"
    );
    let wall: Vec<&&str> = rows.iter().filter(|m| m.contains("wall.p3d")).collect();
    assert_eq!(wall.len(), 1, "one per model: {rows:?}");
    assert!(wall[0].contains("2 times"), "{wall:?}");
    assert!(!rows.iter().any(|m| m.contains("house.p3d")), "{rows:?}");
    // drawn as a mark at their place, and left alone on disk
    let marks = h
        .state()
        .model_shapes()
        .into_iter()
        .filter(|s| matches!(s, OverlayShape::Footprint { points, .. } if points.is_empty()))
        .count();
    assert_eq!(marks, 2);
    assert_eq!(
        std::fs::read(dir.join("edits/objects.toml")).unwrap(),
        before
    );
}

#[test]
fn a_new_language_or_mods_folder_reads_the_models_again() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let loader: LoadModels = Arc::new(move |_, request| {
        log.lock().unwrap().push(request.language.clone());
        Err(ModelsError::other("stopped"))
    });
    let app = open(root.path(), Vec::new(), lib)
        .with_preferences(root.path().join("settings.toml"))
        .with_model_loader(loader);
    let mut h = settled(app);
    h.state_mut().prefs.models.language = "german".into();
    h.run_steps(2);
    step_until_settled(&mut h);
    assert_eq!(*seen.lock().unwrap(), ["english", "german"]);
}

#[test]
fn the_models_tab_holds_the_mods_folder_and_the_language() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let settings = root.path().join("settings.toml");
    let app = open(root.path(), Vec::new(), lib).with_preferences(settings.clone());
    let mut h = settled(app);
    h.state_mut().open_settings();
    h.run_steps(3);
    h.get_by_label("Models").click();
    h.run_steps(3);
    assert!(h.query_by_label("Language of in-game names").is_some());
    h.get_by_label("Mods folder").focus();
    h.run_steps(2);
    h.get_by_label("Mods folder").type_text("/srv/mods");
    h.run_steps(3);
    assert_eq!(
        Preferences::load(&settings).unwrap().models.mods_path,
        Some("/srv/mods".into())
    );
}
