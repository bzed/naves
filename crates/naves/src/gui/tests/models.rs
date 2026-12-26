// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The model browser on the general catalogue, against synthetic installs: real PBOs with synthetic MLOD models.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;

use dayzmake_core::p3d::{Face, LOD, P3D, Point, Vertex};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable};
use naves_core::edits::objects::ObjectEdits;
use naves_core::objects::{PlacedObject, piece_transform};
use naves_core::prefs::ToolPaths;
use naves_export::model_catalog::{ModelCatalog, ResolvedMod};
use naves_export::tools::{locate_game_preferring_with, locate_preferring_with};

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::edit::place::outline_of;
use crate::gui::levels::Level;
use crate::gui::testing::FakeViewport;
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::{LoadModels, ModelsError};

const HOUSE: &str = "dz\\structures\\residential\\house.p3d";

/// Packs `files` (name inside the archive, bytes) with `prefix` to `root/<pbo>`.
pub(super) fn pack(root: &Path, pbo: &str, prefix: &str, files: &[(&str, Vec<u8>)]) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), prefix).unwrap();
    for (name, bytes) in files {
        std::fs::write(tree.path().join(name), bytes).unwrap();
    }
    let mut warnings = Warnings::new();
    let packed =
        PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings).unwrap();
    let mut bytes = Vec::new();
    packed.write(&mut bytes).unwrap();
    let path = root.join(pbo);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// An MLOD model whose visible box runs from `min` to `max`.
pub(super) fn model(min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
    let point = |at: [f32; 3]| {
        let mut point = Point::new();
        point.coords = (at[0], at[1], at[2]);
        point
    };
    let mut lod = LOD::new(1.0);
    lod.points = vec![point(min), point(max), point([max[0], min[1], min[2]])];
    lod.face_normals = vec![(0.0, 1.0, 0.0)];
    let mut face = Face::new();
    for index in 0..3 {
        let mut vertex = Vertex::new();
        vertex.point_index = index;
        face.vertices.push(vertex);
    }
    lod.faces = vec![face];
    let mut p3d = P3D::new(0x101);
    p3d.lods.push(lod);
    p3d.lods.push(LOD::new(1.0e13));
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

pub(super) fn config(name: &str, classes: &str) -> Vec<u8> {
    format!(
        "class CfgPatches {{ class {name} {{ requiredAddons[] = {{}}; }}; }};\n\
         class CfgVehicles {{ {classes} }};\n"
    )
    .into_bytes()
}

pub(super) fn class(name: &str, model: &str, more: &str) -> String {
    format!("class {name} {{ scope = 2; model = \"\\{model}\"; {more} }};\n")
}

/// A house with a name (12 m long, 9 m wide) and an oak without a class, in the game in `game`.
pub(super) fn write_game(game: &Path) {
    pack(
        game,
        "Addons/house.pbo",
        "DZ\\structures\\residential",
        &[
            ("house.p3d", model([0.0; 3], [9.0, 5.0, 12.0])),
            (
                "config.cpp",
                config(
                    "house",
                    &class("Land_House", HOUSE, "displayName = \"Red house\";"),
                ),
            ),
        ],
    );
    pack(
        game,
        "Addons/plants.pbo",
        "DZ\\plants\\tree",
        &[("t_oak.p3d", model([0.0; 3], [2.0, 8.0, 3.0]))],
    );
}

/// A placed model at `at`, with no turn and its own size.
pub(super) fn placed(
    id: u64,
    at: (f64, f64),
    model: &str,
) -> naves_core::edits::objects::PlacedModel {
    use naves_core::edits::By;
    use naves_core::edits::objects::{HeightMode, NewModel, PlacedModel};
    PlacedModel::from_new(
        id,
        NewModel {
            model: model.to_string(),
            at,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::default(),
            earthwork: None,
            by: By::default(),
        },
    )
}

/// The app on the Objects level with `write` applied to the game install, after the catalogue is read.
fn open_with(root: &Path, write: impl FnOnce(&Path)) -> NavesApp {
    let dir = project(root);
    let env = FakeEnv::new(&root.join("fake")).unwrap();
    let tools = env.tools();
    // the empty archives of the fake install would be warnings of every test
    let game = &tools.binarize.dayz;
    std::fs::remove_dir_all(game).unwrap();
    std::fs::create_dir_all(game).unwrap();
    write(game);
    let mut app = NavesApp::open(&dir, Box::new(move || Ok(tools.clone()))).unwrap();
    wait_for_the_models(&mut app);
    app
}

pub(super) fn wait_for_the_models(app: &mut NavesApp) {
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while app.catalog_job.is_some() || app.browser.is_loading() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the models"
        );
        app.poll_background();
        std::thread::yield_now();
    }
}

/// The groups of the list in their order.
fn groups_of(app: &mut NavesApp) -> Vec<String> {
    let found = app.found(Level::Objects);
    let mut groups: Vec<String> = found.items.iter().map(|i| i.group.clone()).collect();
    groups.dedup();
    groups
}

/// The Objects level with the groups of the road pieces folded, so that the general models are in view.
fn on_objects(app: NavesApp) -> Harness<'static, NavesApp> {
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    h.key_press(Key::Num7);
    h.run_steps(3);
    let groups: std::collections::BTreeSet<String> = h
        .state()
        .browser
        .road_items()
        .iter()
        .map(|i| i.group.clone())
        .collect();
    h.state_mut().prefs.map.folded.insert("7".into(), groups);
    h.run_steps(3);
    h
}

fn search(h: &mut Harness<'_, NavesApp>, text: &str) {
    h.state_mut().palette.search = text.to_string();
    h.run_steps(3);
}

#[test]
fn model_rows_show_name_class_and_size() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_objects(open_with(root.path(), write_game));
    // the folded groups of road pieces above leave the rows below them too little room in the usual window
    h.set_size(egui::vec2(1180.0, 900.0));
    h.run_steps(3);
    assert!(h.query_by_label("Red house").is_some(), "the in-game name");
    // the row is named by the model; what its tooltip says is its description
    assert!(
        h.query_all_by_label("Red house").any(|node| {
            node.accesskit_node()
                .description()
                .is_some_and(|text| text.contains("From the game"))
        }),
        "a row named Red house"
    );
    assert!(
        h.query_by_label("Land_House").is_some(),
        "the class below it"
    );
    assert!(h.query_by_label("12×9 m").is_some(), "length by width");
    assert!(h.query_by_label("Buildings: Residential").is_some());
    // the plants of Náves come before it, and the list is only as high as the panel
    search(&mut h, "oak");
    assert!(
        h.query_by_label("t_oak").is_some(),
        "no name: the file name"
    );
    assert!(
        h.query_by_label("t_oak.p3d").is_some(),
        "no class: the file"
    );
    assert!(
        h.query_by_label("3.0×2.0 m").is_some(),
        "small: one decimal"
    );
    assert!(h.query_by_label("Plants: Tree").is_some());
}

#[test]
fn a_long_name_ends_before_the_size() {
    let root = tempfile::tempdir().unwrap();
    let h = on_objects(open_with(root.path(), |game| {
        pack(
            game,
            "Addons/house.pbo",
            "DZ\\structures\\residential",
            &[
                ("house.p3d", model([0.0; 3], [90.0, 5.0, 120.0])),
                (
                    "config.cpp",
                    config(
                        "house",
                        &class(
                            "Land_House",
                            HOUSE,
                            "displayName = \"An exceptionally long name of a very large house\";",
                        ),
                    ),
                ),
            ],
        );
    }));
    // the name as drawn in the row, which has no accessible name of its own
    let name = h.get(By::new().predicate(|node| {
        node.author_id() == Some("row-name:An exceptionally long name of a very large house")
    }));
    let size = h.get_by_label("120×90 m");
    assert!(
        name.rect().right() <= size.rect().left(),
        "{:?} {:?}",
        name.rect(),
        size.rect()
    );
}

#[test]
fn a_footprint_larger_than_the_row_is_shown_whole() {
    use crate::gui::palette::footprint_fit;
    let square = |half: f32| vec![(-half, -half), (half, -half), (half, half), (-half, half)];
    // 2 px per metre: 4 m fits, 51 m is shrunk until it is 22 px high
    assert!((footprint_fit(&square(2.0)) - 1.0).abs() < 1e-6);
    let fit = footprint_fit(&square(25.5));
    assert!((25.5 * 2.0 * 2.0 * fit - 22.0).abs() < 1e-3, "{fit}");
    assert!((footprint_fit(&[]) - 1.0).abs() < 1e-6);
}

#[test]
fn a_mod_model_carries_its_chip() {
    const MOD: &str = "A Very Long Mod Name For Testing";
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), write_game);
    let dir = root.path().join("tentmod");
    pack(
        &dir,
        "Addons/content.pbo",
        "TentMod",
        &[("tent.p3d", model([0.0; 3], [3.0, 2.0, 4.0]))],
    );
    let chosen = vec![ResolvedMod {
        workshop_id: Some(1),
        name: MOD.to_string(),
        dir,
    }];
    let loader: LoadModels = Arc::new(move |tools, _| {
        ModelCatalog::open(
            &tools.dayz,
            &chosen,
            "english",
            &tools.cache_dir.join("catalog"),
        )
        .map_err(|e| ModelsError::other(e.to_string()))
    });
    let mut app = app.with_model_loader(loader);
    wait_for_the_models(&mut app);
    let mut h = on_objects(app);
    h.get_by_label("Mod: A Very Long M…").click();
    h.run_steps(3);
    assert!(h.query_by_label("tent").is_some());
    assert!(h.query_by_label("Red house").is_none());
    assert!(h.query_by_label("A Very Long M…").is_some(), "shortened");
    h.get_by_label("A Very Long M…").hover();
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains(MOD).next().is_some(),
        "the full name on hover"
    );
}

#[test]
fn chips_of_mods_with_one_name_stay_apart() {
    use crate::gui::models::short_mod_name;
    let name = "A Very Long Mod Name For Testing";
    let first = short_mod_name(&format!("{name} (2000000001)"));
    let second = short_mod_name(&format!("{name} (2000000002)"));
    assert_ne!(first, second);
    assert!(first.chars().count() <= 18, "{first}");
    assert_eq!(short_mod_name("Tents (11)"), "Tents (11)");
    // a name that fits is not marked as cut
    assert_eq!(short_mod_name("Tents (2000000001)"), "Tents (…00001)");
}

#[test]
fn category_chips_filter_the_list() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_objects(open_with(root.path(), write_game));
    for chip in ["All", "Buildings", "Plants", "Roads"] {
        assert!(h.query_by_label(chip).is_some(), "{chip}");
    }
    assert!(h.query_by_label("Military").is_none(), "no such models");
    h.get_by_label("Plants").click();
    h.run_steps(3);
    assert!(h.query_by_label("t_oak").is_some());
    assert!(h.query_by_label("Red house").is_none());
    // the chip holds while a search is showing
    search(&mut h, "red");
    assert!(h.query_by_label("Red house").is_none());
    assert!(h.query_by_label("Nothing matches.").is_some());
    search(&mut h, "");
    h.get_by_label("All").click();
    h.run_steps(3);
    assert!(h.query_by_label("Red house").is_some());
}

#[test]
fn typing_searches_the_general_catalog() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_objects(open_with(root.path(), write_game));
    for query in ["house red", "Land_House", "residential"] {
        search(&mut h, query);
        assert!(h.query_by_label("Red house").is_some(), "{query}");
        assert!(h.query_by_label("t_oak").is_none(), "{query}");
    }
}

#[test]
fn a_frame_with_nothing_changed_builds_and_searches_nothing() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_objects(open_with(root.path(), write_game));
    search(&mut h, "house");
    let before = h.state().browser.counts();
    assert!(before.searches > 0 && before.lists > 0, "{before:?}");
    h.run_steps(20);
    assert_eq!(h.state().browser.counts(), before);
    search(&mut h, "oak");
    let after = h.state().browser.counts();
    assert_eq!(after.searches, before.searches + 1, "one search per query");
    assert_eq!(after.listings, before.listings, "the items are made once");
}

#[test]
fn the_catalog_loads_off_the_ui_thread() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), write_game);
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let loader: LoadModels = Arc::new(move |tools, _| {
        gate.lock().unwrap().recv().unwrap();
        ModelCatalog::open(
            &tools.dayz,
            &[],
            "english",
            &tools.cache_dir.join("catalog"),
        )
        .map_err(|e| ModelsError::other(e.to_string()))
    });
    let mut h = state_harness(app.with_model_loader(loader));
    step_until(&mut h, |h| {
        h.state().catalog_job.is_none() && h.state().job.is_none()
    });
    h.key_press(Key::Num7);
    h.run_steps(3);
    assert!(h.state().browser.is_loading());
    assert!(
        h.query_by_label("Reading the models of the game…")
            .is_some(),
        "a frame is drawn while the reading waits"
    );
    assert!(h.query_by_label("Red house").is_none());
    // the road pieces work meanwhile
    search(&mut h, "bridge");
    assert!(h.query_by_label("Nothing matches.").is_none());
    search(&mut h, "");
    release.send(()).unwrap();
    step_until(&mut h, |h| !h.state().browser.is_loading());
    h.run_steps(3);
    search(&mut h, "house");
    assert!(h.query_by_label("Red house").is_some());
    assert!(
        h.query_by_label("Reading the models of the game…")
            .is_none()
    );
}

/// The app whose tools and game folder are located as the real app locates them, from the environment `env`.
fn open_located(dir: &Path, env: Vec<(&'static str, PathBuf)>) -> NavesApp {
    let lookup = move |env: &[(&'static str, PathBuf)], key: &str| {
        env.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone().into_os_string())
    };
    let other = env.clone();
    let tools = move || {
        locate_preferring_with(&ToolPaths::default(), &|key| lookup(&env, key), None)
            .map_err(|e| e.to_string())
    };
    let game = move || {
        locate_game_preferring_with(&ToolPaths::default(), &|key| lookup(&other, key), None)
            .map_err(ModelsError::from)
    };
    let mut app = NavesApp::open_locating(dir, Box::new(tools), Box::new(game)).unwrap();
    wait_for_the_models(&mut app);
    app
}

#[test]
fn a_missing_server_does_not_hide_the_models() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let game = root.path().join("game");
    write_game(&game);
    // no Steam, no DayZ Tools, no server: only the game and a cache folder
    let h = on_objects(open_located(
        &dir,
        vec![
            ("DAYZ", game),
            ("XDG_CACHE_HOME", root.path().join("cache")),
        ],
    ));
    assert!(h.query_by_label("Red house").is_some());
}

#[test]
fn a_game_folder_that_is_not_there_says_how_to_set_it() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let h = on_objects(open_located(
        &dir,
        vec![("DAYZ", root.path().join("nowhere"))],
    ));
    assert!(
        h.query_by_label_contains("DayZ is not in the folder that DAYZ names")
            .is_some()
    );
    // the variable wins over the settings, so they are not the place to go
    assert!(
        h.query_by_label_contains("Settings, External tools")
            .is_none()
    );
    assert!(h.query_by_label_contains("Preferences").is_none());
}

#[test]
fn a_folder_without_the_game_says_so_and_how_to_set_it() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let empty = root.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let h = on_objects(open_located(
        &dir,
        vec![
            ("DAYZ", empty),
            ("XDG_CACHE_HOME", root.path().join("cache")),
        ],
    ));
    assert!(h.query_by_label_contains("no PBOs found").is_some());
    assert!(
        h.query_by_label_contains("Set the DayZ folder in Settings, External tools.")
            .is_some()
    );
}

#[test]
fn a_cache_that_cannot_be_written_does_not_blame_the_game_folder() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let game = root.path().join("game");
    write_game(&game);
    let file = root.path().join("file");
    std::fs::write(&file, b"").unwrap();
    let h = on_objects(open_located(
        &dir,
        vec![("DAYZ", game), ("XDG_CACHE_HOME", file)],
    ));
    assert!(h.query_by_label_contains("No game models").is_some());
    assert!(h.query_by_label_contains("DayZ folder").is_none());
}

#[test]
fn a_changed_path_during_a_read_starts_one_more_read_after_it() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), write_game);
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let started = Arc::new(AtomicUsize::new(0));
    let reads = Arc::clone(&started);
    let loader: LoadModels = Arc::new(move |_, _| {
        let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
        gate.lock().unwrap().recv().unwrap();
        Err(ModelsError::other(format!("read {n}")))
    });
    let mut app = app.with_model_loader(loader);
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while started.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the first read never started");
        std::thread::yield_now();
    }
    for _ in 0..3 {
        app.reload_catalog();
    }
    for _ in 0..8 {
        release.send(()).unwrap();
    }
    wait_for_the_models(&mut app);
    assert_eq!(started.load(Ordering::SeqCst), 2);
    // the outdated result is dropped
    let h = on_objects(app);
    assert!(h.query_by_label_contains("read 2").is_some());
}

#[test]
fn what_could_not_be_read_is_counted() {
    let root = tempfile::tempdir().unwrap();
    let h = on_objects(open_with(root.path(), |game| {
        write_game(game);
        std::fs::write(game.join("Addons/broken.pbo"), b"not an archive").unwrap();
    }));
    // Steam repairs a damaged archive of the game, so it is told
    assert!(
        h.query_by_label_contains("while reading the models")
            .is_some()
    );
}

#[test]
fn a_road_piece_is_listed_once_with_its_class() {
    let root = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&root.path().join("other")).unwrap();
    let catalog =
        naves_export::catalog_read::road_catalog(&env.tools(), &env.tools().cache_dir).unwrap();
    let piece = catalog.bridges().first().unwrap().model.clone();
    let lower = piece.to_ascii_lowercase();
    let (folder, file) = lower.rsplit_once('\\').unwrap();
    let mut app = open_with(root.path(), |game| {
        pack(
            game,
            "Addons/bridge.pbo",
            folder,
            &[
                (file, model([0.0; 3], [8.0, 1.0, 30.0])),
                (
                    "config.cpp",
                    config("bridge", &class("Land_TheBridge", &lower, "")),
                ),
            ],
        );
    });
    let items = app.items();
    let id = format!("model.{piece}");
    let road = items.iter().find(|i| i.id == id).expect("the road item");
    assert_eq!(road.detail.as_deref(), Some("Land_TheBridge"));
    assert!(crate::gui::palette::search_rank(road, "thebridge").is_some());
    let mut h = on_objects(app);
    search(&mut h, "land_thebridge");
    assert_eq!(h.query_all_by_label("Land_TheBridge").count(), 1);
}

#[test]
fn a_general_model_is_outlined_as_the_build_turns_it() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), |game| {
        pack(
            game,
            "Addons/odd.pbo",
            "DZ\\structures\\residential",
            &[("odd.p3d", model([1.0, 0.0, 2.0], [3.0, 1.0, 8.0]))],
        );
    });
    let path = "dz\\structures\\residential\\odd.p3d";
    let origin = WorldPoint { x: 100.0, y: 200.0 };
    for (yaw, unit) in [(0.0_f64, 1.0_f64), (90.0, 1.0), (30.0, 2.0)] {
        let outline = outline_of(app.footprint(None, path), origin, yaw, unit).expect("an outline");
        let transform = piece_transform(
            &PlacedObject {
                id: None,
                model: path.to_string(),
                x: origin.x,
                y: origin.y,
                yaw: yaw.to_radians(),
                scale: unit,
            },
            0.0,
        );
        let t = transform.map(f64::from);
        for (x, z) in [(1.0, 2.0), (3.0, 2.0), (3.0, 8.0), (1.0, 8.0)] {
            let east = t[9] + x * t[0] + z * t[6];
            let north = t[11] + x * t[2] + z * t[8];
            assert!(
                outline
                    .iter()
                    .any(|p| (p.x - east).hypot(p.y - north) < 1e-3),
                "yaw {yaw}: ({east}, {north}) is a corner of {outline:?}"
            );
        }
    }
    // the box is off the origin: at yaw 0 north of it, at 90 to the east
    // (a hundredfold, so that the box is larger than the hit tolerance of the origin)
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    let app = h.state();
    let hit = |yaw, x, y| app.piece_hit(path, origin, yaw, 100.0, WorldPoint { x, y });
    assert!(hit(0.0, 300.0, 800.0));
    assert!(!hit(0.0, 300.0, -400.0));
    assert!(hit(90.0, 700.0, 0.0));
}

#[test]
fn the_footprint_stands_around_the_author_zero() {
    let root = tempfile::tempdir().unwrap();
    // the box of the model is centred on its bounding centre, which is at (5, 3, -6) from the author's zero
    let app = open_with(root.path(), |game| {
        pack(
            game,
            "Addons/centred.pbo",
            "DZ\\structures\\residential",
            &[(
                "off.p3d",
                naves_formats::odol::synthetic::boxed_model_bytes(
                    [-3.0, -1.0, -4.0],
                    [3.0, 1.0, 4.0],
                    [5.0, 3.0, -6.0],
                ),
            )],
        );
    });
    let path = "dz\\structures\\residential\\off.p3d";
    let origin = WorldPoint { x: 100.0, y: 200.0 };
    for (yaw, unit) in [(0.0_f64, 1.0_f64), (90.0, 1.0), (30.0, 2.0)] {
        let outline = outline_of(app.footprint(None, path), origin, yaw, unit).expect("an outline");
        let (sin, cos) = yaw.to_radians().sin_cos();
        // x from 2 to 8 and z from -10 to -2 of the author's coordinates
        for (x, z) in [(2.0, -10.0), (8.0, -10.0), (8.0, -2.0), (2.0, -2.0)] {
            let east = origin.x + unit * (x * cos + z * sin);
            let north = origin.y + unit * (z * cos - x * sin);
            assert!(
                outline
                    .iter()
                    .any(|p| (p.x - east).hypot(p.y - north) < 1e-3),
                "yaw {yaw}: ({east}, {north}) is a corner of {outline:?}"
            );
        }
    }
    // the size in the list does not change
    let model = app
        .browser
        .catalog()
        .and_then(|c| c.model(path))
        .expect("the model");
    assert_eq!(model.bounds.size(), [6.0, 2.0, 8.0]);
}

/// An MLOD box from x 4 to 6 and z -9 to -3; its bounding centre, which `binarize` computes, is (5, 3, -6).
fn mlod_off_centre() -> Vec<u8> {
    use dayzmake_core::p3d::{Face, LOD, P3D, Point, Vertex};
    let mut lod = LOD::new(1.0);
    for at in [(4.0, 1.0, -9.0), (6.0, 5.0, -3.0), (6.0, 1.0, -9.0)] {
        let mut point = Point::new();
        point.coords = at;
        lod.points.push(point);
    }
    lod.face_normals = vec![(0.0, 1.0, 0.0)];
    let mut face = Face::new();
    for index in 0..3 {
        let mut vertex = Vertex::new();
        vertex.point_index = index;
        face.vertices.push(vertex);
    }
    lod.faces = vec![face];
    let mut p3d = P3D::new(0x101);
    p3d.lods = vec![lod];
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

#[test]
fn the_outline_of_an_mlod_model_stands_around_the_author_zero() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), |game| {
        pack(
            game,
            "Addons/mlod.pbo",
            "DZ\\structures\\residential",
            &[("mlod.p3d", mlod_off_centre())],
        );
    });
    let path = "dz\\structures\\residential\\mlod.p3d";
    let origin = WorldPoint { x: 100.0, y: 200.0 };
    let outline = outline_of(app.footprint(None, path), origin, 0.0, 1.0).expect("an outline");
    for (x, z) in [(4.0, -9.0), (6.0, -9.0), (6.0, -3.0), (4.0, -3.0)] {
        assert!(
            outline
                .iter()
                .any(|p| (p.x - (origin.x + x)).hypot(p.y - (origin.y + z)) < 1e-3),
            "({x}, {z}) is a corner of {outline:?}"
        );
    }
}

#[test]
fn a_rail_model_is_outlined_where_the_build_puts_it() {
    let root = tempfile::tempdir().unwrap();
    let (min, max, centre) = ([-1.0, 0.0, -2.5], [1.0, 1.0, 2.5], [0.5, 0.0, 4.0]);
    let mut app = open_with(root.path(), |game| {
        pack(
            game,
            "Addons/structures_rail.pbo",
            "DZ\\structures\\rail\\misc",
            &[(
                "rail_crossing_block_10.p3d",
                naves_formats::odol::synthetic::boxed_model_bytes(min, max, centre),
            )],
        );
    });
    app.catalog = Some(Arc::new(naves_core::catalog::testing::synthetic_catalog()));
    // the middle of the outline, along the model and across it
    let middle = |preset: Option<&str>, model: &str| {
        let outline = app.footprint(preset, model).expect("an outline");
        let (along, across) = outline
            .iter()
            .fold((0.0, 0.0), |sum, p| (sum.0 + p.0 / 4.0, sum.1 + p.1 / 4.0));
        ((along * 100.0).round(), (across * 100.0).round())
    };
    // what the build generates stands by its bounding centre, what the user places by its author's zero: for a piece the
    // road catalogue has a size of, and for one only the general catalogue has
    let track = "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d";
    let block = naves_core::rail::CROSSING_BLOCK_10;
    for (model, placed) in [(track, (350.0, 150.0)), (block, (400.0, 50.0))] {
        assert_eq!(middle(Some("rail"), model), (0.0, 0.0), "{model}");
        assert_eq!(middle(None, model), placed, "{model}");
        // put in the place of a piece of road it is like one the user placed
        assert_eq!(middle(Some("road"), model), placed, "{model}");
    }
}

#[test]
fn a_picked_model_of_the_catalog_is_placed_from_the_list() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let env = FakeEnv::new(&root.path().join("fake")).unwrap();
    let tools = env.tools();
    let game = &tools.binarize.dayz;
    std::fs::remove_dir_all(game).unwrap();
    write_game(game);
    let mut app = NavesApp::open(&dir, Box::new(move || Ok(tools.clone()))).unwrap();
    wait_for_the_session(&mut app);
    wait_for_the_models(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = on_objects(app.with_views(views));
    handle.borrow_mut().focus = Some(ViewFocus {
        center: WorldPoint { x: 650.0, y: 550.0 },
        span_m: 100.0,
    });
    h.run_steps(3);
    let house = "dz\\structures\\residential\\house.p3d";
    h.get_by_label("Red house").click();
    h.run_steps(3);
    assert_eq!(h.state().item, Some(format!("model.{house}")));
    assert_eq!(h.state().tool, crate::gui::shortcuts::ToolId::ADD);
    assert!(h.query_by_label("Picked model").is_some());
    assert!(h.query_by_label("Last used").is_some());
    let footprint = |h: &Harness<'_, NavesApp>, wanted_ghost: bool| {
        h.state()
            .model_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                OverlayShape::Footprint { points, ghost, .. } if ghost == wanted_ghost => {
                    Some(points)
                }
                _ => None,
            })
            .expect("a footprint")
    };
    let at = WorldPoint { x: 650.0, y: 550.0 };
    handle.borrow_mut().queued.push(ViewEvent::Hover {
        at,
        on: Pointed::flat(at),
    });
    h.run_steps(3);
    assert!(!footprint(&h, true).is_empty(), "the ghost has its outline");
    handle.borrow_mut().queued.push(ViewEvent::Click {
        at,
        modifiers: Modifiers::NONE,
        on: Pointed::flat(at),
    });
    h.run_steps(3);
    let saved = ObjectEdits::load(&dir).unwrap().models;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].model, house);
    assert!(
        !footprint(&h, false).is_empty(),
        "the placed model has its outline"
    );
    // the properties of the selected model call it what the list calls it
    assert!(h.query_by_label("house").is_none());
}

#[test]
fn a_search_orders_the_groups_of_both_sources_by_their_best_hit() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), |game| {
        write_game(game);
        pack(
            game,
            "Addons/asphalt.pbo",
            "DZ\\structures\\industrial",
            &[
                (
                    "config.cpp",
                    config(
                        "asphalt",
                        &class(
                            "Land_Asphalt_Plant",
                            "DZ\\structures\\industrial\\plant.p3d",
                            "",
                        ),
                    ),
                ),
                ("plant.p3d", model([0.0; 3], [4.0, 4.0, 4.0])),
            ],
        );
    });
    let mut h = on_objects(app);
    search(&mut h, "asphalt");
    let groups = groups_of(h.state_mut());
    let general = groups
        .iter()
        .position(|g| g == "Buildings: Industrial")
        .expect("the class hit");
    let road = groups
        .iter()
        .position(|g| g == "Pieces, asphalt")
        .expect("the road pieces of the group");
    assert!(general < road, "{groups:?}");
}

#[test]
fn the_items_of_a_group_keep_the_order_of_the_search() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), |game| {
        write_game(game);
        pack(
            game,
            "Addons/sheds.pbo",
            "DZ\\structures\\industrial",
            &[
                (
                    "config.cpp",
                    config(
                        "sheds",
                        &[
                            class(
                                "Land_Crane_One",
                                "DZ\\structures\\industrial\\one.p3d",
                                "displayName = \"Zulu\";",
                            ),
                            class(
                                "Land_Two",
                                "DZ\\structures\\industrial\\two.p3d",
                                "displayName = \"Crane Alpha\";",
                            ),
                        ]
                        .concat(),
                    ),
                ),
                ("one.p3d", model([0.0; 3], [4.0, 4.0, 4.0])),
                ("two.p3d", model([0.0; 3], [4.0, 4.0, 4.0])),
            ],
        );
    });
    let mut h = on_objects(app);
    search(&mut h, "crane");
    let expected: Vec<String> = h
        .state()
        .browser
        .catalog()
        .unwrap()
        .search("crane", usize::MAX)
        .iter()
        .map(|m| format!("model.{}", m.path))
        .collect();
    let listed: Vec<String> = h
        .state_mut()
        .found(Level::Objects)
        .items
        .iter()
        .map(|i| i.id.clone())
        .collect();
    assert_eq!(expected.len(), 2);
    assert_eq!(listed, expected);
}

#[test]
fn folds_of_model_groups_survive_while_the_models_are_read() {
    let root = tempfile::tempdir().unwrap();
    let app = open_with(root.path(), write_game);
    let path = naves_core::prefs::default_path(&root.path().join("config/naves"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let loader: LoadModels = Arc::new(move |_, _| {
        gate.lock().unwrap().recv().unwrap();
        Err(ModelsError::other("stopped"))
    });
    let mut app = app.with_preferences(path).with_model_loader(loader);
    app.prefs
        .map
        .folded
        .insert("7".into(), ["Buildings: Residential".to_string()].into());
    let mut h = state_harness(app);
    step_until(&mut h, |h| {
        h.state().catalog_job.is_none() && h.state().job.is_none()
    });
    h.key_press(Key::Num7);
    h.run_steps(3);
    assert!(h.state().prefs.map.folded["7"].contains("Buildings: Residential"));
    release.send(()).unwrap();
}

#[test]
fn an_agent_of_the_editor_searches_the_models_it_has_read() {
    use super::agent::{agent_with, json_of};

    let mut a = agent_with(false, |root, dir| {
        let game = root.join("game");
        write_game(&game);
        let loader: LoadModels = Arc::new(move |dirs, _| {
            ModelCatalog::open(&game, &[], "english", &dirs.cache_dir.join("catalog"))
                .map_err(|e| ModelsError::other(e.to_string()))
        });
        app(root, dir).with_model_loader(loader)
    });
    step_until(&mut a.h, |h| !h.state().browser.is_loading());
    let found = json_of(&a.call("catalog_search", &serde_json::json!({"query": "red house"})));
    assert_eq!(found["models"][0]["path"], HOUSE, "{found}");
    assert_eq!(found["models"][0]["name"], "Red house", "{found}");
    assert_eq!(found["total"], 1, "{found}");
}
