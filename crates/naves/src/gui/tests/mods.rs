// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Mods section of the project settings, with synthetic Steam libraries and mods folders.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::edits::objects::ObjectEdits;
use naves_core::prefs::{Preferences, ThemeChoice};
use naves_core::project::{ModRef, Project};

use super::edit::wait_for_the_session;
use super::models::{model, pack, wait_for_the_models, write_game};
use super::*;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::mods::ListMods;
use crate::gui::worker::{LoadModels, ModelsError};
use naves_export::model_catalog::Installed;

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

#[test]
fn a_new_mods_folder_reads_the_models_again() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let local = root.path().join("local");
    std::fs::create_dir_all(local.join("Tents/addons")).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let loader: LoadModels = Arc::new(move |_, request| {
        log.lock().unwrap().push(request.mods.len());
        Err(ModelsError::other("stopped"))
    });
    let tents = ModRef {
        workshop_id: None,
        name: "Tents".into(),
        folder: Some("Tents".into()),
    };
    let app = open(root.path(), vec![tents], lib)
        .with_preferences(root.path().join("settings.toml"))
        .with_model_loader(loader);
    let mut h = settled(app);
    h.state_mut().prefs.models.mods_path = Some(local);
    h.run_steps(2);
    step_until_settled(&mut h);
    assert_eq!(*seen.lock().unwrap(), [0, 1]);
}

const UNUSABLE: &str = "▲ Cannot be used: no PBO in its addons folder";

#[test]
fn a_mod_without_a_pbo_is_marked_and_check_again_reads_it() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    // a download that has only made the folder so far
    let item = lib.join("steamapps/workshop/content/221100/42");
    std::fs::create_dir_all(&item).unwrap();
    let dir = project(root.path());
    let mut p = Project::load(&dir).unwrap();
    p.mods = vec![workshop(42, "Castle")];
    p.save(&dir).unwrap();
    let mut edits = ObjectEdits::default();
    edits.models.push(super::models::placed(
        1,
        (47.55, 12.975),
        "item42\\item42.p3d",
    ));
    edits.next_id = 2;
    edits.save(&dir).unwrap();
    let mut app = open_dir(root.path(), &dir, lib.clone());
    wait_for_the_session(&mut app);
    let mut h = on_project(app);

    assert!(h.query_by_label(UNUSABLE).is_some());
    assert!(h.query_by_label("Open in the Workshop").is_some());
    let messages = |h: &Harness<'_, NavesApp>| {
        h.state()
            .problems
            .rows
            .iter()
            .map(|p| p.message.clone())
            .collect::<Vec<_>>()
    };
    let rows = messages(&h);
    assert!(
        rows.iter()
            .any(|m| m.contains("Castle") && m.contains("no PBO")),
        "{rows:?}"
    );
    let model = rows.iter().find(|m| m.contains("item42.p3d")).unwrap();
    assert!(model.contains("may come from Castle"), "{model}");

    // the download finishes
    library(root.path(), &[(42, "Castle")]);
    click(&mut h, "Check again");
    assert!(h.query_by_label(UNUSABLE).is_none());
    assert!(category_names(h.state()).contains(&"Castle".to_string()));
    assert_eq!(messages(&h), Vec::<String>::new());
}

#[test]
fn one_listing_runs_and_one_waits() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let scanned = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&scanned);
    let lister: ListMods = Arc::new(move |_, mods_path| {
        log.lock().unwrap().push(mods_path.map(Path::to_path_buf));
        gate.lock().unwrap().recv().unwrap();
        Installed::default()
    });
    let mut app = open(root.path(), Vec::new(), lib).with_mod_lister(lister);
    wait_for_the_models(&mut app);
    app.open_mod_list();
    app.poll_background();
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while scanned.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the first listing never started");
        std::thread::yield_now();
    }
    assert!(app.busy(), "the window waits for the listing");
    // the list is closed and opened, and the path typed, while the first one runs
    for typed in ["/m", "/mo", "/mod", "/mods"] {
        app.close_mod_list();
        app.open_mod_list();
        app.prefs.models.mods_path = Some(typed.into());
        app.poll_background();
    }
    assert_eq!(scanned.lock().unwrap().len(), 1);
    for _ in 0..8 {
        release.send(()).unwrap();
    }
    while app.listing_mods() {
        assert!(Instant::now() < deadline, "timed out waiting for the list");
        app.poll_background();
        std::thread::yield_now();
    }
    assert_eq!(*scanned.lock().unwrap(), [None, Some("/mods".into())]);
}

#[test]
fn the_window_is_busy_while_the_models_are_read() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let loader: LoadModels = Arc::new(move |_, _| {
        gate.lock().unwrap().recv().unwrap();
        Err(ModelsError::other("stopped"))
    });
    let app = open(root.path(), Vec::new(), lib).with_model_loader(loader);
    let mut h = state_harness(app);
    step_until(&mut h, |h| {
        let app = h.state();
        app.job.is_none() && app.source_job.is_none() && app.roads_job.is_none()
    });
    step_until(&mut h, |h| {
        h.state().catalog_job.is_none() && h.state().preview_job.is_none()
    });
    assert!(h.state().busy());
    release.send(()).unwrap();
    step_until_settled(&mut h);
    assert!(!h.state().busy());
}

#[test]
fn the_unknown_models_are_looked_for_when_something_changed() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let dir = project(root.path());
    let mut edits = ObjectEdits::default();
    edits.models.push(super::models::placed(
        1,
        (47.55, 12.975),
        "castle\\wall.p3d",
    ));
    edits.next_id = 2;
    edits.save(&dir).unwrap();
    let mut app = open_dir(root.path(), &dir, lib);
    wait_for_the_session(&mut app);
    let mut h = on_project(app);
    let looks = h.state().unknown_model_looks();
    assert!(looks > 0);
    h.run_steps(20);
    assert_eq!(h.state().unknown_model_looks(), looks);
    h.state_mut().delete_object(1).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().unknown_model_looks(), looks + 1);
    assert!(
        !h.state()
            .problems
            .rows
            .iter()
            .any(|p| p.message.contains("wall.p3d"))
    );
}

#[test]
fn what_cannot_be_added_is_not_offered() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let local = root.path().join("local");
    for folder in ["Tent", "  "] {
        std::fs::create_dir_all(local.join(folder).join("addons")).unwrap();
    }
    let settings = root.path().join("settings.toml");
    let mut prefs = Preferences::default();
    prefs.models.mods_path = Some(local);
    prefs.save(&settings).unwrap();
    let chosen = ModRef {
        workshop_id: None,
        name: "old".into(),
        folder: Some("tent".into()),
    };
    let app = open(root.path(), vec![chosen.clone()], lib).with_preferences(settings);
    let mut h = on_project(app);
    click(&mut h, "Add mod");
    step_until(&mut h, |h| !h.state().listing_mods());
    h.run_steps(3);
    assert!(
        h.query_by_label("Tent: a chosen folder has this name")
            .is_some()
    );
    assert!(h.query_by_label("  : its name cannot be stored").is_some());
    assert_eq!(saved(&h), [chosen]);
}

#[test]
fn the_mods_folder_is_trimmed_and_keeps_its_spaces_while_typed() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let settings = root.path().join("settings.toml");
    let app = open(root.path(), Vec::new(), lib).with_preferences(settings.clone());
    let mut h = settled(app);
    h.state_mut().open_settings();
    h.run_steps(3);
    h.get_by_label("Models").click();
    h.run_steps(3);
    h.get_by_label("Mods folder").focus();
    h.run_steps(2);
    for typed in [" /srv/my", " ", "mods "] {
        h.get_by_label("Mods folder").type_text(typed);
        h.run_steps(2);
    }
    assert_eq!(
        Preferences::load(&settings).unwrap().models.mods_path,
        Some("/srv/my mods".into())
    );
}

#[test]
fn a_damaged_archive_of_a_mod_is_counted() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[(42, "Answer")]);
    let addons = lib.join("steamapps/workshop/content/221100/42/addons");
    std::fs::write(addons.join("broken.pbo"), b"not an archive").unwrap();
    let mut app = open(root.path(), vec![workshop(42, "Answer")], lib);
    wait_for_the_models(&mut app);
    let mut h = on_project(app);
    h.key_press(egui::Key::Num7);
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("while reading the models")
            .is_some()
    );
}

#[test]
fn check_again_is_there_for_any_chosen_mod() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[(42, "Answer")]);
    let mut app = open(root.path(), vec![workshop(42, "Answer")], lib.clone());
    wait_for_the_models(&mut app);
    let mut h = on_project(app);
    // Steam updates the mod: one model more
    let dir = lib.join("steamapps/workshop/content/221100/42");
    pack(
        &dir,
        "addons/more.pbo",
        "Item42More",
        &[("more.p3d", model([0.0; 3], [1.0; 3]))],
    );
    let has_more = |h: &Harness<'_, NavesApp>| {
        h.state()
            .browser
            .catalog()
            .and_then(|c| c.model("item42more\\more.p3d"))
            .is_some()
    };
    assert!(!has_more(&h));
    click(&mut h, "Check again");
    assert!(has_more(&h));
}

#[test]
fn models_of_edits_that_nothing_has_are_problems_too() {
    use naves_core::edits::objects::{NewBridge, NewObjectEdit, ObjectAction};
    use naves_core::edits::{By, Earthwork};

    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let dir = project(root.path());
    let mut edits = ObjectEdits::default();
    edits
        .set_object_edit(NewObjectEdit {
            object: "road/123:1-5/4".parse().unwrap(),
            generated_model: "dz\\structures\\residential\\house.p3d".to_string(),
            generated_at: (47.55, 12.975),
            generated_yaw_deg: 0.0,
            edit: ObjectAction::Replaced {
                model: "castle\\wall.p3d".to_string(),
            },
            by: By::User,
        })
        .unwrap();
    edits
        .set_bridge(NewBridge {
            at: (47.551, 12.976),
            ways: vec![naves_core::edits::ElementId::from_raw(123).unwrap()],
            model: "castle\\bridge.p3d".to_string(),
            yaw_deg: None,
            offset_m: 0.0,
            earthwork: Earthwork::Fit,
            by: By::User,
        })
        .unwrap();
    // a plant of Náves comes with the program
    edits
        .set_object_edit(NewObjectEdit {
            object: "veg/dwarf_pine:1:1/4".parse().unwrap(),
            generated_model: "dz\\plants\\tree\\t_oak.p3d".to_string(),
            generated_at: (47.552, 12.977),
            generated_yaw_deg: 0.0,
            edit: ObjectAction::Replaced {
                model: naves_export::plant_library::LIBRARY[0].path.to_uppercase(),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&dir).unwrap();
    let mut app = open_dir(root.path(), &dir, lib);
    wait_for_the_session(&mut app);
    let h = on_project(app);
    let rows: Vec<&str> = h
        .state()
        .problems
        .rows
        .iter()
        .map(|p| p.message.as_str())
        .collect();
    for model in ["wall.p3d", "bridge.p3d"] {
        assert_eq!(
            rows.iter().filter(|m| m.contains(model)).count(),
            1,
            "{model}: {rows:?}"
        );
    }
    assert!(
        !rows.iter().any(|m| m.to_lowercase().contains("mugo")),
        "{rows:?}"
    );
}

#[test]
fn what_could_not_be_listed_of_the_installed_mods_is_told_as_problems() {
    let root = tempfile::tempdir().unwrap();
    let lib = library(root.path(), &[]);
    let lister: ListMods = Arc::new(|_, _| Installed {
        warnings: vec!["one".to_string(), "two".to_string()],
        ..Installed::default()
    });
    let mut app = open(root.path(), Vec::new(), lib).with_mod_lister(lister);
    wait_for_the_models(&mut app);
    let mut h = on_project(app);
    click(&mut h, "Add mod");
    assert!(
        h.query_by_label("● 2 problems while reading the installed mods")
            .is_some()
    );
}
