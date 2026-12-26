// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The general catalog of models, against synthetic installs: real PBOs with synthetic MLOD models,
//! text configs and stringtables. One ignored test reads the DayZ install.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test code; failing loudly is the point"
)]

mod pbo_pack;

use std::path::{Path, PathBuf};

use dayzmake_core::measure::Bounds;
use dayzmake_core::p3d::{Face, LOD, P3D, Point, Tagg, Vertex};
use naves_core::prefs::ToolPaths;
use naves_core::project::ModRef;
use naves_export::game_files::{GameFiles, GameFilesError};
use naves_export::model_catalog::{
    Category, ModPlaces, ModelCatalog, ModelInfo, ModelSource, ResolvedMod, Unusable, WhyMissing,
    installed, resolve_mods,
};
use naves_export::plant_library::{LIBRARY, LIBRARY_FILES, LIBRARY_NAME, LIBRARY_PBO};
use naves_export::tools::steam_libraries_preferring_with;
use pbo_pack::pack;

const HOUSE: &str = "dz\\structures\\residential\\house.p3d";

/// A point of an MLOD model.
fn point(at: [f32; 3]) -> Point {
    let mut point = Point::new();
    point.coords = (at[0], at[1], at[2]);
    point
}

/// An MLOD model: a visual LOD with a triangle whose box is `min` to `max` (none when `visual` is false),
/// and a Geometry LOD with the property `class` when `class` is given.
fn model_with(min: [f32; 3], max: [f32; 3], class: Option<&str>, visual: bool) -> Vec<u8> {
    let mut p3d = P3D::new(0x101);
    if visual {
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
        p3d.lods.push(lod);
    }
    let mut geometry = LOD::new(1.0e13);
    if let Some(class) = class {
        let mut data = vec![0u8; 128];
        data[..5].copy_from_slice(b"class");
        data[64..64 + class.len()].copy_from_slice(class.as_bytes());
        geometry.taggs.push(Tagg::new(1, "#Property#", data));
    }
    p3d.lods.push(geometry);
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

fn model(min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
    model_with(min, max, None, true)
}

fn unit() -> Vec<u8> {
    model([0.0; 3], [1.0; 3])
}

/// A `config.cpp` with a `CfgVehicles` of `classes`.
fn config(name: &str, classes: &str) -> Vec<u8> {
    format!(
        "class CfgPatches {{ class {name} {{ requiredAddons[] = {{}}; }}; }};\n\
         class CfgVehicles {{ {classes} }};\n"
    )
    .into_bytes()
}

fn class(name: &str, model: &str, more: &str) -> String {
    format!("class {name} {{ scope = 2; model = \"\\{model}\"; {more} }};\n")
}

/// A game and a folder for mods and the cache, all below one temporary folder.
struct Install {
    dir: tempfile::TempDir,
    game: PathBuf,
    cache: PathBuf,
}

impl Install {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        std::fs::create_dir_all(&game).unwrap();
        let cache = dir.path().join("cache");
        Self { dir, game, cache }
    }

    /// The mod folder `name` with one PBO.
    fn add_mod(
        &self,
        name: &str,
        workshop_id: Option<u64>,
        prefix: &str,
        files: &[(&str, Vec<u8>)],
    ) -> ResolvedMod {
        let dir = self.dir.path().join("mods").join(name);
        pack(&dir, "addons/content.pbo", prefix, files);
        ResolvedMod {
            workshop_id,
            name: name.to_string(),
            dir,
        }
    }

    fn open(&self, mods: &[ResolvedMod]) -> ModelCatalog {
        ModelCatalog::open(&self.game, mods, "english", &self.cache).unwrap()
    }
}

/// The models of the game and the mods: the plants of Náves are in every catalog.
fn models(catalog: &ModelCatalog) -> Vec<&ModelInfo> {
    let all = catalog.models().iter();
    all.filter(|m| m.source != ModelSource::Library).collect()
}

fn paths(catalog: &ModelCatalog) -> Vec<&str> {
    models(catalog).iter().map(|m| m.path.as_str()).collect()
}

fn size(bounds: Bounds) -> [f32; 3] {
    bounds.size()
}

#[test]
fn models_of_game_and_mod_are_listed_with_their_source() {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[("House.p3d", model([0.0; 3], [2.0, 3.0, 4.0]))],
    );
    let tent = install.add_mod("TentMod", Some(123), "TentMod", &[("tent.p3d", unit())]);
    let catalog = install.open(&[tent]);

    assert_eq!(paths(&catalog), [HOUSE, "tentmod\\tent.p3d"]);
    let house = catalog
        .model("DZ/Structures/Residential/House.p3d")
        .unwrap();
    assert_eq!(house.source, ModelSource::Game);
    for (got, want) in size(house.bounds).into_iter().zip([2.0, 3.0, 4.0]) {
        assert!((got - want).abs() < 1e-3, "{got}");
    }
    let tent = catalog.model("tentmod\\tent.p3d").unwrap();
    assert_eq!(
        tent.source,
        ModelSource::Mod {
            workshop_id: Some(123),
            name: "TentMod".to_string()
        }
    );
    assert!(catalog.model("tentmod\\none.p3d").is_none());
    assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
}

#[test]
fn the_model_catalog_has_the_plant_library() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    // a mod that brings a copy of one, as the mod of another world does
    let copy = install.add_mod(
        "World",
        None,
        "naves\\plants\\pinus_mugo",
        &[("b_pinusmugo_flat.p3d", unit())],
    );
    for mods in [&[][..], &[copy]] {
        let catalog = install.open(mods);
        assert_eq!(LIBRARY_NAME, "Náves plants");
        for plant in &LIBRARY {
            let model = catalog.model(&plant.path.to_uppercase()).unwrap();
            assert_eq!(model.source, ModelSource::Library, "{}", plant.path);
            assert_eq!(model.category, Category::Plants, "{}", plant.path);
            let corners = [
                (model.bounds.min, plant.bbox_min),
                (model.bounds.max, plant.bbox_max),
            ];
            for (got, want) in corners {
                let near = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.01);
                assert!(near, "{}: {got:?} is not {want:?}", plant.path);
            }
            // its zero is on the ground: what is over it is as high as the plant, 1 m and 2.5 m
            let height = if plant == &LIBRARY[0] { 1.0 } else { 2.5 };
            let top = model.centre[1] + model.bounds.max[1];
            assert!((top - height).abs() < 0.01, "{}: {top} m", plant.path);
        }
        assert_eq!(found(&catalog, "mugo", 10).len(), LIBRARY.len());
        assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
        // and what its materials name can be read like a file of the game
        let texture = "naves\\plants\\pinus_mugo\\pinusmugo_ca.paa";
        let (_, read) = catalog.files().read_many(&[texture]).pop().unwrap();
        let shipped = LIBRARY_FILES
            .iter()
            .find(|(name, _)| texture.ends_with(&name.replace('/', "\\")))
            .unwrap();
        assert!(read.unwrap() == shipped.1, "another {texture}");
    }
}

#[test]
fn the_archive_of_the_plant_library_is_written_only_when_it_differs() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let first = install.open(&[]);
    let archive = install.cache.join("naves-plants/addons").join(LIBRARY_PBO);
    let written = std::fs::read(&archive).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let set_old = || {
        let file = std::fs::File::options().write(true).open(&archive).unwrap();
        file.set_modified(old).unwrap();
    };
    let modified = || std::fs::metadata(&archive).unwrap().modified().unwrap();
    set_old();
    install.open(&[]);
    assert_eq!(modified(), old, "the same files are not written again");
    // the archive of another version of the program
    pack(
        &install.cache.join("naves-plants"),
        &format!("addons/{LIBRARY_PBO}"),
        "naves\\plants",
        &[("pinus_mugo/b_pinusmugo_flat.p3d", unit())],
    );
    set_old();
    let again = install.open(&[]);
    assert_ne!(modified(), old);
    let whole = std::fs::read(&archive).unwrap() == written;
    assert!(whole, "the archive is that of this program again");
    assert_eq!(again.models(), first.models());
}

#[test]
fn a_plant_library_that_cannot_be_written_leaves_the_models_of_the_game() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    std::fs::create_dir_all(&install.cache).unwrap();
    std::fs::write(install.cache.join("naves-plants"), "a file, no folder").unwrap();
    let catalog = install.open(&[]);
    assert_eq!(catalog.models().len(), 1);
    let (lines, count) = catalog.problems();
    assert_eq!(count, 1, "{lines:?}");
    assert!(
        lines[0].starts_with("the plants of Náves are left out: "),
        "{lines:?}"
    );
}

#[test]
fn the_classes_of_a_model_are_grouped() {
    let install = Install::new();
    let classes = [
        "class Hidden_House { scope = 0; model = \"\\dz\\structures\\residential\\house.p3d\"; displayName = \"Hidden\"; };",
        &class("A_House", HOUSE, "displayName = \"Red house\";"),
        &class("B_House", HOUSE, "descriptionShort = \"A home.\";"),
    ]
    .join("\n");
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[
            ("house.p3d", unit()),
            ("config.cpp", config("house", &classes)),
        ],
    );
    let catalog = install.open(&[]);

    assert_eq!(paths(&catalog), [HOUSE]);
    let house = &catalog.models()[0];
    assert_eq!(house.classes, ["A_House", "B_House", "Hidden_House"]);
    assert_eq!(house.display_name.as_deref(), Some("Red house"));
    assert_eq!(house.description.as_deref(), Some("A home."));
}

#[test]
fn categories_follow_the_folder_table() {
    let install = Install::new();
    let table = [
        ("DZ\\structures\\roads\\parts", Category::Roads),
        ("DZ\\structures_sakhal\\roads", Category::Roads),
        ("DZ\\structures\\residential", Category::Buildings),
        ("DZ\\structures_bliss\\industrial", Category::Buildings),
        ("DZ\\structures_takistan\\specific", Category::Buildings),
        ("DZ\\structures\\ruins", Category::Buildings),
        ("DZ\\structures\\military", Category::Military),
        ("DZ\\structures_bliss\\rail", Category::Rail),
        ("DZ\\structures\\walls", Category::Props),
        ("DZ\\structures\\signs", Category::Props),
        ("DZ\\plants\\tree", Category::Plants),
        ("DZ\\plants_bliss\\building", Category::Plants),
        ("DZ\\water_bliss\\ponds", Category::Water),
        ("DZ\\rocks", Category::Props),
        ("DZ\\gear\\tools", Category::Props),
        ("somewhere\\else", Category::Props),
    ];
    for (i, (prefix, _)) in table.iter().enumerate() {
        pack(
            &install.game,
            &format!("addons/p{i}.pbo"),
            prefix,
            &[("m.p3d", unit())],
        );
    }
    let barrel = install.add_mod(
        "Barrels",
        None,
        "DZ\\structures\\roads",
        &[("barrel.p3d", unit())],
    );
    let catalog = install.open(&[barrel]);

    for (prefix, want) in &table {
        let path = format!("{prefix}\\m.p3d");
        assert_eq!(&catalog.model(&path).unwrap().category, want, "{path}");
    }
    assert_eq!(
        catalog
            .model("dz\\structures\\roads\\barrel.p3d")
            .unwrap()
            .category,
        Category::Mod("Barrels".to_string())
    );
}

#[test]
fn a_mod_model_overrides_the_vanilla_path() {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[("house.p3d", unit())],
    );
    let bigger = install.add_mod(
        "Bigger",
        Some(7),
        "DZ\\structures\\residential",
        &[("house.p3d", model([0.0; 3], [5.0; 3]))],
    );
    let catalog = install.open(&[bigger]);

    assert_eq!(paths(&catalog), [HOUSE]);
    let house = &catalog.models()[0];
    assert!(matches!(house.source, ModelSource::Mod { .. }));
    assert!((size(house.bounds)[0] - 5.0).abs() < 1e-3);
}

#[test]
fn a_broken_pbo_in_a_mod_is_a_warning() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let tent = install.add_mod("Tent", None, "Tent", &[("tent.p3d", unit())]);
    std::fs::write(tent.dir.join("addons/broken.pbo"), b"\0garbage").unwrap();
    let catalog = install.open(&[tent]);

    assert_eq!(paths(&catalog), ["dz\\a\\a.p3d", "tent\\tent.p3d"]);
    assert!(
        catalog.warnings().iter().any(|w| w.contains("broken.pbo")),
        "{:?}",
        catalog.warnings()
    );
}

/// The names of the files in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn the_caches_are_in_the_given_folder() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let tent = install.add_mod("Tent", Some(42), "Tent", &[("tent.p3d", unit())]);
    let first = install.open(std::slice::from_ref(&tent));

    assert_eq!(
        names(&install.cache),
        [
            "config-42.json",
            "config-naves-plants.json",
            "config-vanilla.json",
            "naves-plants",
            "shapes-42.json",
            "shapes-naves-plants.json",
            "shapes-vanilla.json"
        ]
    );
    // a second open reads them and gives the same
    let second = install.open(&[tent]);
    assert_eq!(first.models(), second.models());
}

#[test]
fn a_mod_name_with_a_separator_is_no_path() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let mut tent = install.add_mod("Tent", None, "Tent", &[("tent.p3d", unit())]);
    tent.name = "../../escape/me".to_string();
    let catalog = install.open(&[tent]);

    assert_eq!(models(&catalog).len(), 2);
    assert_eq!(names(&install.cache).len(), 7);
    for name in names(&install.cache) {
        assert!(!name.contains("escape"), "{name}");
    }
    assert!(!install.dir.path().join("escape").exists());
}

/// A game with one model with the property `class` and the box x 1 to 3, z 2 to 5, and `classes`.
fn turned_install(classes: &str) -> Install {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[
            (
                "house.p3d",
                model_with([1.0, 0.0, 2.0], [3.0, 1.0, 5.0], Some("house"), true),
            ),
            ("config.cpp", config("house", classes)),
        ],
    );
    install
}

#[test]
fn the_land_class_gives_the_box() {
    let classes = [
        class("A_Other", HOUSE, ""),
        class("Land_House", HOUSE, "reversed = 1;"),
    ]
    .join("\n");
    let catalog = turned_install(&classes).open(&[]);

    let entry = catalog.map_entry(HOUSE).unwrap();
    assert_eq!(entry.class.as_deref(), Some("CfgVehicles/Land_House"));
    // the core's box is that of the file turned about the author's zero; the game turns the binarized model about
    // its bounding centre, here (1.5, 0.5, 2.5), so the box of the catalogue is turned about that
    let model = &catalog.models()[0];
    close(model.centre, [1.5, 0.5, 2.5]);
    close(model.bounds.min, [-1.5, -0.5, -2.5]);
    close(model.bounds.max, [0.5, 0.5, 0.5]);
}

#[test]
fn another_reversed_class_does_not_turn_the_box() {
    let classes = class("Other_Thing", HOUSE, "reversed = 1;");
    let catalog = turned_install(&classes).open(&[]);

    let entry = catalog.map_entry(HOUSE).unwrap();
    assert_eq!(entry.class, None);
    let model = &catalog.models()[0];
    close(model.bounds.min, [-0.5, -0.5, -0.5]);
    close(model.bounds.max, [1.5, 0.5, 2.5]);
    assert_eq!(catalog.models()[0].classes, ["Other_Thing"]);
}

fn close(got: [f32; 3], want: [f32; 3]) {
    assert!(
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3),
        "{got:?} != {want:?}"
    );
}

#[test]
fn the_box_of_an_mlod_model_is_around_the_centre_binarize_gives_it() {
    let install = Install::new();
    // the Geometry LOD has no point, which counts as one at the author's zero
    pack(
        &install.game,
        "addons/a.pbo",
        "DZ\\a",
        &[("a.p3d", model([4.0, 1.0, -9.0], [6.0, 5.0, -3.0]))],
    );
    let catalog = install.open(&[]);

    let found = &catalog.models()[0];
    close(found.centre, [3.0, 2.5, -4.5]);
    close(found.bounds.min, [1.0, -1.5, -4.5]);
    close(found.bounds.max, [3.0, 2.5, 1.5]);
}

#[test]
fn a_model_without_a_visual_mesh_is_left_out() {
    let install = Install::new();
    pack(
        &install.game,
        "addons/a.pbo",
        "DZ\\a",
        &[
            ("a.p3d", unit()),
            ("helper.p3d", model_with([0.0; 3], [1.0; 3], None, false)),
        ],
    );
    let catalog = install.open(&[]);

    assert_eq!(paths(&catalog), ["dz\\a\\a.p3d"]);
}

#[test]
fn an_unresolved_string_key_falls_back_to_the_file_name() {
    let install = Install::new();
    let classes = [class(
        "A_House",
        HOUSE,
        "displayName = \"$STR_nowhere\"; descriptionShort = \"$STR_house\";",
    )]
    .join("\n");
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[
            ("house.p3d", unit()),
            ("config.cpp", config("house", &classes)),
            (
                "stringtable.csv",
                b"\"Language\",\"original\",\"english\",\n\"STR_house\",\"x\",\"A small house\",\n"
                    .to_vec(),
            ),
        ],
    );
    let catalog = install.open(&[]);

    let house = &catalog.models()[0];
    assert_eq!(house.display_name, None);
    assert_eq!(house.description.as_deref(), Some("A small house"));
}

#[test]
fn workshop_items_inside_the_game_folder_are_not_vanilla() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    pack(
        &install.game,
        "@Linked/addons/m.pbo",
        "linked",
        &[("linked.p3d", unit())],
    );
    pack(
        &install.game,
        "steamapps/workshop/content/221100/5/addons/w.pbo",
        "workshop",
        &[("item.p3d", unit())],
    );
    let catalog = install.open(&[]);

    assert_eq!(paths(&catalog), ["dz\\a\\a.p3d"]);
    assert!(catalog.files().get("linked\\linked.p3d").is_none());
    assert!(catalog.files().get("workshop\\item.p3d").is_none());
}

fn files_install() -> (Install, ResolvedMod) {
    let install = Install::new();
    pack(
        &install.game,
        "addons/a.pbo",
        "DZ\\a",
        &[
            ("Data/One.txt", b"one".to_vec()),
            ("two.txt", b"two".to_vec()),
        ],
    );
    let extra = install.add_mod("Extra", None, "extra", &[("three.txt", b"three".to_vec())]);
    (install, extra)
}

#[test]
fn game_files_lookup_ignores_case_and_separators() {
    let (install, extra) = files_install();
    let catalog = install.open(&[extra]);

    for path in ["dz\\a\\data\\one.txt", "DZ/A/DATA/ONE.TXT"] {
        assert_eq!(
            catalog.files().get(path).unwrap().path,
            "DZ\\a\\Data\\One.txt",
            "{path}"
        );
    }
    assert!(catalog.files().get("dz\\a\\none.txt").is_none());
}

#[test]
fn game_files_read_many_keeps_the_input_order() {
    let (install, extra) = files_install();
    let catalog = install.open(&[extra]);
    let wanted = [
        "extra\\three.txt",
        "dz/a/two.txt",
        "DZ\\a\\data\\one.txt",
        "dz\\a\\two.txt",
    ];

    let read = catalog.files().read_many(&wanted);

    let got: Vec<(&str, &[u8])> = read
        .iter()
        .map(|(path, data)| (path.as_str(), data.as_deref().unwrap()))
        .collect();
    assert_eq!(
        got,
        [
            (wanted[0], b"three".as_slice()),
            (wanted[1], b"two".as_slice()),
            (wanted[2], b"one".as_slice()),
            (wanted[3], b"two".as_slice()),
        ]
    );
}

#[test]
fn game_files_a_missing_path_is_an_error_of_that_path_only() {
    let (install, extra) = files_install();
    let catalog = install.open(&[extra]);

    let read = catalog
        .files()
        .read_many(&["dz\\a\\none.txt", "dz\\a\\two.txt"]);

    assert!(matches!(&read[0].1, Err(GameFilesError::NotFound(path)) if path == "dz\\a\\none.txt"));
    assert_eq!(read[1].1.as_deref().unwrap(), b"two");
}

#[test]
fn a_mod_listed_twice_is_read_once() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let tent = install.add_mod("Tent", Some(3), "Tent", &[("tent.p3d", unit())]);
    let catalog = install.open(&[tent.clone(), tent]);

    assert_eq!(models(&catalog).len(), 2);
    assert_eq!(catalog.warnings(), ["the mod Tent is chosen twice"]);
}

#[test]
fn a_game_that_is_not_there_is_an_error() {
    let install = Install::new();
    let why = ModelCatalog::open(&install.game, &[], "english", &install.cache)
        .map(|_| ())
        .unwrap_err()
        .to_string();
    assert!(why.contains("game"), "{why}");
}

#[test]
fn a_mod_that_vanished_is_a_warning_and_the_game_stays() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let gone = ResolvedMod {
        workshop_id: None,
        name: "Gone".to_string(),
        dir: install.dir.path().join("gone"),
    };
    let catalog = install.open(std::slice::from_ref(&gone));
    assert_eq!(paths(&catalog), ["dz\\a\\a.p3d"]);
    let warnings = catalog.warnings().join("\n");
    assert!(warnings.contains("Gone"), "{warnings}");
    let [unusable] = catalog.unusable() else {
        panic!("{:?}", catalog.unusable());
    };
    assert_eq!(unusable.dir, gone.dir);
    assert!(
        matches!(unusable.why, Unusable::Unreadable(_)),
        "{unusable:?}"
    );
    // the files of the build leave it out too
    let (files, notes) = GameFiles::open(&install.game, &[gone]).unwrap();
    assert!(files.get("dz\\a\\a.p3d").is_some());
    assert!(notes.join("\n").contains("Gone"), "{notes:?}");
}

#[test]
fn a_mod_folder_without_a_pbo_is_a_warning() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let dir = install.dir.path().join("empty");
    std::fs::create_dir_all(dir.join("addons")).unwrap();
    let catalog = install.open(&[ResolvedMod {
        workshop_id: None,
        name: "Empty".to_string(),
        dir: dir.clone(),
    }]);
    assert_eq!(
        catalog
            .unusable()
            .iter()
            .map(|m| (&m.dir, &m.why))
            .collect::<Vec<_>>(),
        [(&dir, &Unusable::NoPbo)]
    );
    let warnings = catalog.warnings().join("\n");
    assert!(
        warnings.contains("Empty") && warnings.contains("PBO"),
        "{warnings}"
    );
}

#[test]
fn two_mods_with_one_name_stay_apart() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let mut first = install.add_mod("first", Some(11), "First", &[("one.p3d", unit())]);
    let mut second = install.add_mod("second", None, "Second", &[("two.p3d", unit())]);
    first.name = "Tents".to_string();
    second.name = "Tents".to_string();
    let catalog = install.open(&[first, second]);

    let category = |path: &str| catalog.model(path).unwrap().category.clone();
    assert_eq!(
        category("first\\one.p3d"),
        Category::Mod("Tents (11)".into())
    );
    assert_eq!(
        category("second\\two.p3d"),
        Category::Mod("Tents (second)".into())
    );
}

#[test]
fn the_languages_of_the_stringtables_are_told() {
    let install = Install::new();
    pack(
        &install.game,
        "addons/a.pbo",
        "DZ\\a",
        &[
            ("a.p3d", unit()),
            (
                "stringtable.csv",
                b"Language,original,english,german\n$STR_a,A,A,A\n".to_vec(),
            ),
        ],
    );
    let catalog = install.open(&[]);
    assert_eq!(catalog.languages(), ["original", "english", "german"]);
}

/// A Workshop content folder with one item per id, and a mods folder, below `root`.
fn places(root: &Path) -> ModPlaces {
    ModPlaces {
        workshop: vec![root.join("content")],
        mods_path: Some(root.join("local")),
    }
}

fn by_id(id: u64, name: &str) -> ModRef {
    ModRef {
        workshop_id: Some(id),
        name: name.to_string(),
        folder: None,
    }
}

fn by_folder(folder: &str) -> ModRef {
    ModRef {
        workshop_id: None,
        name: folder.to_string(),
        folder: Some(folder.to_string()),
    }
}

#[test]
fn workshop_mods_are_found_by_id() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("content/1234/addons")).unwrap();
    std::fs::create_dir_all(root.path().join("local/@Tents")).unwrap();

    let (mut found, missing) = resolve_mods(
        &[by_id(1234, "Some mod"), by_folder("@tents")],
        &places(root.path()),
    );
    // Windows opens `@Tents` as `@tents`, and the path then keeps the case it was asked with
    let real = |dir: PathBuf| dir.canonicalize().unwrap();
    for one in &mut found {
        one.dir = real(std::mem::take(&mut one.dir));
    }

    assert_eq!(missing, []);
    assert_eq!(
        found,
        [
            ResolvedMod {
                workshop_id: Some(1234),
                name: "Some mod".to_string(),
                dir: real(root.path().join("content/1234")),
            },
            ResolvedMod {
                workshop_id: None,
                name: "@tents".to_string(),
                dir: real(root.path().join("local/@Tents")),
            },
        ]
    );
}

#[test]
fn a_missing_mod_is_reported_not_fatal_on_open() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let root = install.dir.path();
    std::fs::create_dir_all(root.join("local")).unwrap();

    let (found, missing) =
        resolve_mods(&[by_id(99, "Castle"), by_folder("nowhere")], &places(root));
    assert_eq!(found, []);
    assert_eq!(
        missing.iter().map(|m| m.why).collect::<Vec<_>>(),
        [WhyMissing::NotDownloaded, WhyMissing::FolderNotThere]
    );
    let text = missing[0].to_string();
    for part in [
        "Castle",
        "99",
        "not subscribed or downloaded",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=99",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(missing[1].to_string().contains("nowhere"));

    let no_path = ModPlaces::default();
    let (_, missing) = resolve_mods(&[by_folder("tents")], &no_path);
    assert_eq!(missing[0].why, WhyMissing::NoModsFolder);

    // the game's models are still there
    assert_eq!(models(&install.open(&found)).len(), 1);
}

#[test]
fn a_folder_name_that_leaves_the_mods_folder_is_not_followed() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("local")).unwrap();
    std::fs::create_dir_all(root.path().join("content")).unwrap();
    let (found, missing) = resolve_mods(&[by_folder("..")], &places(root.path()));
    assert_eq!(found, []);
    assert_eq!(missing.len(), 1);
}

#[test]
fn the_installed_mods_are_the_workshop_items_and_the_folders() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("lib");
    let steamapps = library.join("steamapps");
    let content = steamapps.join("workshop/content/221100");
    std::fs::create_dir_all(content.join("42/addons")).unwrap();
    std::fs::write(
        steamapps.join("appmanifest_221100.acf"),
        "\"AppState\"\n{\n}\n",
    )
    .unwrap();
    std::fs::write(content.join("42/meta.cpp"), "name = \"Answer\";\n").unwrap();
    let local = root.path().join("local");
    std::fs::create_dir_all(local.join("@Tents/Addons")).unwrap();
    std::fs::create_dir_all(local.join("notamod")).unwrap();

    let places = ModPlaces::of(std::slice::from_ref(&library), Some(local));
    assert_eq!(places.workshop, [content]);
    let found = installed(std::slice::from_ref(&library), places.mods_path.as_deref());

    assert_eq!(found.warnings, [] as [String; 0]);
    assert_eq!(found.folder_error, None);
    // by name
    assert_eq!(found.mods, [by_folder("@Tents"), by_id(42, "Answer")]);
}

#[test]
fn the_catalog_can_be_made_on_a_worker_thread() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<ModelCatalog>();
}

#[test]
#[ignore = "needs DayZ"]
#[expect(
    clippy::print_stdout,
    reason = "a measurement on the real install, run by hand"
)]
fn the_catalog_of_the_installed_game() {
    let game = naves_export::tools::Tools::locate().unwrap().binarize.dayz;
    let cache = tempfile::tempdir().unwrap();
    let mut catalog = None;
    for run in ["cold", "warm"] {
        let start = std::time::Instant::now();
        catalog = Some(ModelCatalog::open(&game, &[], "english", cache.path()).unwrap());
        println!("{run} open: {:.1} s", start.elapsed().as_secs_f64());
    }
    let catalog = catalog.unwrap();
    let mut per_category = std::collections::BTreeMap::new();
    let mut props = std::collections::BTreeMap::new();
    for model in catalog.models() {
        *per_category.entry(model.category.clone()).or_insert(0_u32) += 1;
        if model.category == Category::Props {
            let folder: Vec<&str> = model.path.split('\\').take(3).collect();
            let folder = folder[..folder.len().min(if folder[1].starts_with("structures") {
                3
            } else {
                2
            })]
                .join("\\");
            *props.entry(folder).or_insert(0_u32) += 1;
        }
    }
    println!("{} models: {per_category:?}", catalog.models().len());
    println!("in Props: {props:#?}");
    println!("warnings: {:#?}", catalog.warnings());
    assert_ne!(catalog.models(), []);
    for query in ["wall", "house brick", "a", "land_", "zzzz"] {
        let start = std::time::Instant::now();
        let found = catalog.search(query, usize::MAX).len();
        let took = start.elapsed().as_secs_f64() * 1000.0;
        println!("search {query:?}: {found} models in {took:.1} ms");
    }
}

#[test]
fn the_land_class_of_another_model_does_not_give_the_box() {
    let classes = class("Land_House", HOUSE, "");
    let install = turned_install(&classes);
    let other = install.add_mod(
        "Other",
        None,
        "Other",
        &[(
            "house.p3d",
            model_with([0.0; 3], [7.0; 3], Some("house"), true),
        )],
    );
    let catalog = install.open(&[other]);

    let house = catalog.model("other\\house.p3d").unwrap();
    assert!((size(house.bounds)[0] - 7.0).abs() < 1e-3, "{house:?}");
}

/// The warnings of a first and a second open of `install` with `mods`; the second reads the caches.
fn cold_and_warm(install: &Install, mods: &[ResolvedMod]) -> (Vec<String>, Vec<String>) {
    let cold = install.open(mods).warnings().to_vec();
    let warm = install.open(mods).warnings().to_vec();
    (cold, warm)
}

/// The cache of the core keeps 100 warnings of one name; the catalogue keeps them all, so that the count does
/// not change with a restart.
#[test]
fn the_count_of_many_warnings_of_a_cached_index_stays() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let names: Vec<String> = (0..150).map(|n| format!("c{n:03}\\config.cpp")).collect();
    let mut files: Vec<(&str, Vec<u8>)> = names
        .iter()
        .map(|name| (name.as_str(), b"class CfgVehicles {{{".to_vec()))
        .collect();
    files.push(("tent.p3d", unit()));
    let tent = install.add_mod("Tent", None, "Tent", &files);
    let mods = std::slice::from_ref(&tent);

    let cold = install.open(mods);
    let warm = install.open(mods);

    let (lines, count) = cold.problems();
    assert!(count >= 150, "{count}: {lines:?}");
    assert_eq!(warm.problems(), (lines, count));
    assert_eq!(cold.warnings(), warm.warnings());
}

#[test]
fn the_warnings_of_a_cached_index_stay() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let tent = install.add_mod(
        "Tent",
        None,
        "Tent",
        &[
            ("tent.p3d", unit()),
            ("config.cpp", b"class CfgVehicles {{{".to_vec()),
        ],
    );

    let (cold, warm) = cold_and_warm(&install, &[tent]);

    assert!(
        cold.iter().any(|w| w.contains("api-bad-config")),
        "{cold:?}"
    );
    assert_eq!(warm, cold);
}

/// The start of an MLOD model that ends in its first LOD.
fn truncated() -> Vec<u8> {
    unit()[..20].to_vec()
}

#[test]
fn a_model_that_cannot_be_read_is_a_warning() {
    let install = Install::new();
    let classes = class("A_Broken", "dz\\a\\used.p3d", "");
    pack(
        &install.game,
        "addons/a.pbo",
        "DZ\\a",
        &[
            ("a.p3d", unit()),
            ("used.p3d", truncated()),
            ("config.cpp", config("a", &classes)),
        ],
    );

    let (cold, warm) = cold_and_warm(&install, &[]);

    assert_eq!(cold.len(), 1, "{cold:?}");
    assert!(cold[0].contains("dz\\a\\used.p3d"), "{cold:?}");
    assert!(cold[0].contains("cannot be read: "), "{cold:?}");
    assert_eq!(warm, cold);
}

#[test]
fn many_warnings_of_one_kind_are_counted() {
    let install = Install::new();
    let names: Vec<String> = (0..13).map(|i| format!("m{i:02}.p3d")).collect();
    let files: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), truncated())).collect();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &files);
    for i in 0..12 {
        std::fs::write(
            install.game.join(format!("addons/x{i:02}.pbo")),
            b"\0garbage",
        )
        .unwrap();
    }

    let (cold, warm) = cold_and_warm(&install, &[]);

    let count = |what: &str| cold.iter().filter(|w| w.contains(what)).count();
    assert_eq!(count("cannot be read: "), 10, "{cold:#?}");
    assert!(
        cold.contains(&"3 more warnings [naves-model-unread]".to_string()),
        "{cold:#?}"
    );
    // the files and the shapes both find a broken archive; it is told once
    let unique: std::collections::BTreeSet<&String> = cold.iter().collect();
    assert_eq!(unique.len(), cold.len(), "{cold:#?}");
    assert!(
        cold.contains(&"2 more warnings [api-bad-pbo]".to_string()),
        "{cold:#?}"
    );
    assert_eq!(warm, cold);
}

/// A game with the models `names` in the house folder and a config with `classes`.
fn search_install(names: &[&str], classes: &[String]) -> Install {
    let install = Install::new();
    let mut files: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|name| (format!("{name}.p3d"), unit()))
        .collect();
    files.push((
        "config.cpp".to_string(),
        config("house", &classes.join("\n")),
    ));
    let files: Vec<(&str, Vec<u8>)> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.clone()))
        .collect();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &files,
    );
    install
}

/// A placeable class of the model `name` in the house folder.
fn house_class(class_name: &str, name: &str, more: &str) -> String {
    let model = format!("dz\\structures\\residential\\{name}.p3d");
    class(class_name, &model, more)
}

/// The file names of the models that `query` finds.
fn found<'a>(catalog: &'a ModelCatalog, query: &str, limit: usize) -> Vec<&'a str> {
    catalog
        .search(query, limit)
        .iter()
        .map(|model| model.path.rsplit('\\').next().unwrap())
        .collect()
}

#[test]
fn words_match_in_any_order_and_all_must_match() {
    let classes = [
        house_class("A_One", "one", "displayName = \"Red brick house\";"),
        house_class("A_Two", "two", "displayName = \"Red shed\";"),
        house_class("A_Gone", "gone", "displayName = \"Red brick house\";"),
    ];
    let catalog = search_install(&["one", "two"], &classes).open(&[]);

    // the class of a model that the catalog does not have finds nothing
    assert_eq!(found(&catalog, "brick red", 10), ["one.p3d"]);
    assert_eq!(found(&catalog, "  HOUSE \t red ", 10), ["one.p3d"]);
    assert_eq!(found(&catalog, "red", 10), ["one.p3d", "two.p3d"]);
    assert_eq!(found(&catalog, "residential/one", 10), ["one.p3d"]);
    assert_eq!(found(&catalog, "red brick barn", 10), [""; 0]);
}

#[test]
fn class_name_ranks_before_display_name() {
    let classes = [
        house_class("A_First", "aaa", "displayName = \"Barrel\";"),
        house_class("Old_Barrel", "zzz", ""),
    ];
    let catalog = search_install(&["aaa", "zzz"], &classes).open(&[]);

    assert_eq!(found(&catalog, "barrel", 10), ["zzz.p3d", "aaa.p3d"]);
}

#[test]
fn a_model_with_many_classes_is_found_once() {
    let classes = [
        house_class("Crate_A", "box", ""),
        house_class("Crate_B", "box", ""),
        house_class("Crate_C", "box", ""),
    ];
    let catalog = search_install(&["box"], &classes).open(&[]);

    assert_eq!(found(&catalog, "crate", 10), ["box.p3d"]);
}

#[test]
fn a_class_that_is_not_placeable_finds_its_model() {
    let classes = [
        house_class("A_Visible", "one", ""),
        "class Secret_Base { scope = 0; model = \"\\dz\\structures\\residential\\one.p3d\"; };"
            .to_string(),
    ];
    let catalog = search_install(&["one"], &classes).open(&[]);

    assert_eq!(found(&catalog, "secret", 10), ["one.p3d"]);
}

#[test]
fn the_limit_counts_models() {
    let classes = [
        house_class("Crate_A", "one", ""),
        house_class("Crate_B", "one", ""),
        house_class("Crate_C", "one", ""),
        house_class("Crate_D", "two", ""),
        house_class("Crate_E", "three", ""),
    ];
    let catalog = search_install(&["one", "two", "three"], &classes).open(&[]);

    assert_eq!(found(&catalog, "crate", 2), ["one.p3d", "two.p3d"]);
    assert_eq!(found(&catalog, "crate", usize::MAX).len(), 3);
    assert_eq!(found(&catalog, "crate", 0), [""; 0]);
}

#[test]
fn odd_queries_do_not_hang() {
    let classes = [house_class("A_House", "one", "displayName = \"Häuschen\";")];
    let catalog = search_install(&["one"], &classes).open(&[]);

    let many = "a ".repeat(100_000);
    let long = "é".repeat(100_000);
    for query in ["", "   \t\n", "(((", ".*", "\0", "\\\\\\", "////", &long] {
        assert_eq!(found(&catalog, query, 10), [""; 0], "{query:.20?}");
    }
    // (the plants of Náves match an "a" too, after it)
    assert_eq!(found(&catalog, &many, 1), ["one.p3d"]);
    // the cut is after 256 characters, not bytes: this is 207 characters and more than 256 bytes
    let inside = format!("{}nomatch", "ä ".repeat(100));
    assert_eq!(found(&catalog, &inside, 10), [""; 0]);
    let outside = format!("häuschen{}nomatch", " ".repeat(248));
    assert_eq!(found(&catalog, &outside, 10), ["one.p3d"]);
}

#[test]
fn a_mods_folder_that_is_not_there_says_so() {
    let root = tempfile::tempdir().unwrap();
    let places = places(root.path());

    let (_, missing) = resolve_mods(&[by_folder("tents")], &places);
    assert_eq!(missing[0].why, WhyMissing::ModsFolderUnreadable);
    assert!(
        missing[0].to_string().contains("mods folder"),
        "{}",
        missing[0]
    );

    let found = installed(&[], places.mods_path.as_deref());
    let error = found.folder_error.unwrap();
    assert!(error.contains("local"), "{error}");
}

#[test]
fn a_set_steam_folder_is_the_only_one_searched_as_for_the_tools() {
    let root = tempfile::tempdir().unwrap();
    let library = |name: &str| {
        let dir = root.path().join(name);
        std::fs::create_dir_all(dir.join("steamapps")).unwrap();
        dir
    };
    let home = root.path().join("home");
    std::fs::create_dir_all(home.join(".steam/steam/steamapps")).unwrap();
    let (environment, settings) = (library("environment"), library("settings"));
    let paths = ToolPaths {
        steam_root: Some(settings.clone()),
        ..ToolPaths::default()
    };
    let none = |_: &str| None;
    let env = |key: &str| (key == "STEAM_ROOT").then(|| environment.clone().into_os_string());

    let find = |paths: &ToolPaths, env: &dyn Fn(&str) -> Option<std::ffi::OsString>| {
        steam_libraries_preferring_with(paths, env, Some(home.clone()))
    };
    assert_eq!(find(&paths, &env), std::slice::from_ref(&environment));
    assert_eq!(find(&paths, &none), [settings]);
    assert_eq!(
        find(&ToolPaths::default(), &none),
        [home.join(".steam/steam").canonicalize().unwrap()]
    );
}

#[test]
fn what_cannot_be_read_is_a_problem_and_the_games_repeated_texts_are_not() {
    let install = Install::new();
    std::fs::create_dir_all(install.game.join("addons")).unwrap();
    std::fs::write(install.game.join("addons/games_own.pbo"), b"\0garbage").unwrap();
    // the stringtables of the game repeat some keys
    let texts = b"\"Language\",\"original\",\"english\",\n\"K\",\"a\",\"a\",\n\"K\",\"b\",\"b\",\n";
    pack(
        &install.game,
        "addons/texts.pbo",
        "DZ\\texts",
        &[("stringtable.csv", texts.to_vec())],
    );
    let broken: Vec<(String, Vec<u8>)> = (0..12)
        .map(|n| (format!("bad{n:02}.p3d"), truncated()))
        .collect();
    let files: Vec<(&str, Vec<u8>)> = broken
        .iter()
        .map(|(name, data)| (name.as_str(), data.clone()))
        .collect();
    let tent = install.add_mod("tent", None, "tent", &files);
    let catalog = install.open(&[tent]);

    let all = catalog.warnings().join("\n");
    assert!(all.contains("games_own.pbo"), "{all}");
    let (lines, count) = catalog.problems();
    assert!(all.contains("api-stringtable-row"), "{all}");
    assert!(
        !lines.iter().any(|l| l.contains("api-stringtable-row")),
        "{lines:?}"
    );
    let of_game = lines.iter().filter(|l| l.contains("games_own.pbo")).count();
    assert!(of_game > 0, "{lines:?}");
    // ten of the mod's models are told and one line counts the other two
    assert_eq!(
        (lines.len(), count),
        (of_game + 11, of_game + 12),
        "{lines:?}"
    );
}

#[test]
fn a_mod_whose_pbos_are_all_damaged_is_unusable() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let dir = install.dir.path().join("mods/dead");
    std::fs::create_dir_all(dir.join("addons")).unwrap();
    std::fs::write(dir.join("addons/content.pbo"), b"\0garbage").unwrap();
    let catalog = install.open(&[ResolvedMod {
        workshop_id: None,
        name: "dead".to_string(),
        dir: dir.clone(),
    }]);
    let [unusable] = catalog.unusable() else {
        panic!("{:?}", catalog.unusable());
    };
    assert_eq!(unusable.dir, dir);
    assert!(
        matches!(unusable.why, Unusable::Unreadable(_)),
        "{unusable:?}"
    );
}

/// A cache file as Náves wrote it with dayzmake-core 0.7.2: the warnings inside, beside the index.
#[test]
fn a_cache_file_of_the_old_form_is_built_again() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let first = install.open(&[]);
    let mut indexes = names(&install.cache);
    indexes.retain(|name| name != "naves-plants");
    for name in &indexes {
        let file = install.cache.join(name);
        let stored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        // what the core stores now holds the index and its warnings as Náves wrote them before
        let mut old = stored["index"].clone();
        old["notes"]["lines"] = serde_json::json!([[null, "from the old cache"]]);
        std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();
    }

    let second = install.open(&[]);

    assert_eq!(first.models(), second.models());
    assert!(second.warnings().is_empty(), "{:?}", second.warnings());
    for name in &indexes {
        let stored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(install.cache.join(name)).unwrap()).unwrap();
        assert!(stored.get("warnings").is_some(), "{name}: {stored}");
    }
}

/// Takes all rights from `folder`. [`None`] when it can still be read, as for root.
#[cfg(unix)]
fn lock(folder: &Path) -> Option<impl Drop> {
    use std::os::unix::fs::PermissionsExt;
    struct Unlock(PathBuf);
    impl Drop for Unlock {
        fn drop(&mut self) {
            // the temporary folder could not be removed otherwise
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000)).unwrap();
    let unlock = Unlock(folder.to_path_buf());
    std::fs::read_dir(folder).is_err().then_some(unlock)
}

#[cfg(unix)]
#[test]
fn a_mod_whose_addons_folder_cannot_be_read_is_unusable_with_the_reason() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let tent = install.add_mod("Tent", None, "Tent", &[("tent.p3d", unit())]);
    let addons = tent.dir.join("addons");
    let Some(_unlock) = lock(&addons) else {
        return;
    };

    let catalog = install.open(std::slice::from_ref(&tent));

    let [unusable] = catalog.unusable() else {
        panic!("{:?}", catalog.unusable());
    };
    let Unusable::Unreadable(why) = &unusable.why else {
        panic!("{unusable:?}");
    };
    assert!(
        why.contains("cannot read") && why.contains("addons"),
        "{why}"
    );
    assert!(why.contains("denied"), "{why}");
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_told_once() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let tent = install.add_mod("Tent", None, "Tent", &[("tent.p3d", unit())]);
    let locked = tent.dir.join("locked");
    std::fs::create_dir(&locked).unwrap();
    let Some(_unlock) = lock(&locked) else {
        return;
    };

    let (first, second) = cold_and_warm(&install, std::slice::from_ref(&tent));

    let told: Vec<&String> = first
        .iter()
        .filter(|line| line.contains("not listed"))
        .collect();
    assert_eq!(told.len(), 1, "{first:?}");
    assert!(told[0].contains("locked"), "{told:?}");
    assert_eq!(first, second);
}
