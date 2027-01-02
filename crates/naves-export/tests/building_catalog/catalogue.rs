// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The catalogue of the building models, on synthetic installs, and one test on the real one.

#![expect(clippy::panic, reason = "test code; failing loudly is the point")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use naves_core::buildings::{
    BuildingModel, Category, HouseSet, ModelClimate, PalaceSize, PlaceKind, Purpose, Style,
    neighbours,
};
use naves_core::climate::Climate;
use naves_export::building_catalog::{
    BuildingCatalog, BuildingCatalogError, is_building, is_house, may_be_named, parse_tags,
};
use naves_export::tools::Tools;
use naves_formats::odol::synthetic::model_bytes_with_meshes;
use tempfile::TempDir;

use super::{FLOOR, collision, door, roadway, walls};

#[path = "../pbo_pack/mod.rs"]
mod pbo_pack;

const ARCHIVE: &str = "addons/structures_residential.pbo";
const PREFIX: &str = r"DZ\structures\residential";
const HOUSE: &str = r"dz\structures\residential\houses\house_a.p3d";

/// A house of 10 m x 6 m with one door.
fn model() -> Vec<u8> {
    let doors = [("doors1", door(0.0, -3.0, 0.1))];
    model_bytes_with_meshes(
        Some(&collision(&walls(false), &doors)),
        roadway(&[FLOOR]).as_ref(),
        [0.0; 3],
        false,
    )
}

fn proto(usage: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><prototype><group name=\"Land_House_A\" lootmax=\"2\">\
         <usage name=\"{usage}\"/><usage name=\"Town\"/><container name=\"c\"/></group></prototype>"
    )
}

/// An install in a temporary folder, with a cache folder beside it.
struct Install {
    dir: TempDir,
}

impl Install {
    fn new(files: &[(&str, Vec<u8>)]) -> Install {
        let install = Install {
            dir: tempfile::tempdir().unwrap(),
        };
        install.pack(files);
        install.write_proto("Village");
        install
    }

    fn server(&self) -> PathBuf {
        self.dir.path().join("server")
    }

    fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    fn cache_file(&self) -> PathBuf {
        self.cache().join("buildings").join("catalog.json")
    }

    fn pack(&self, files: &[(&str, Vec<u8>)]) {
        pbo_pack::pack(&self.server(), ARCHIVE, PREFIX, files);
    }

    fn write_proto(&self, usage: &str) {
        let folder = self.server().join("mpmissions/dayzOffline.enoch");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mapgroupproto.xml"), proto(usage)).unwrap();
    }

    fn open(&self, tags: &str) -> BuildingCatalog {
        BuildingCatalog::open_with_tags(&self.server(), &self.cache(), tags).unwrap()
    }
}

fn paths(catalog: &BuildingCatalog) -> Vec<&str> {
    catalog.models().iter().map(|m| m.path.as_str()).collect()
}

fn only(catalog: &BuildingCatalog) -> &BuildingModel {
    let [model] = catalog.models() else {
        panic!("{:?}", paths(catalog));
    };
    model
}

/// Makes the archive unreadable without changing its size or its time.
fn blank(path: &Path) {
    let meta = std::fs::metadata(path).unwrap();
    let len = usize::try_from(meta.len()).unwrap();
    std::fs::write(path, vec![0_u8; len]).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(meta.modified().unwrap()).unwrap();
}

#[test]
fn a_model_is_read_with_its_loot_and_category() {
    let install = Install::new(&[(r"Houses\House_A.p3d", model())]);
    let catalog = install.open("");
    let model = only(&catalog);
    assert_eq!(model.path, HOUSE);
    assert_eq!(model.archive, "structures_residential.pbo");
    assert_eq!(model.category, Category::House);
    assert_eq!(model.storeys, 1);
    assert!((model.weight - 1.0).abs() < 1e-12);
    assert_eq!(model.usage, ["Village", "Town"]);
    assert!(model.loot);
    assert!(model.shape.enterable);
    assert_eq!(model.shape.entrances.len(), 1);
    assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
    let other_case = r"DZ/Structures/Residential/Houses/HOUSE_A.p3d";
    assert_eq!(catalog.get(other_case), Some(model));
    assert_eq!(catalog.get("dz/structures/nothing.p3d"), None);
}

#[test]
fn the_cache_is_used_the_second_time() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let first = install.open("");
    assert!(install.cache_file().is_file());
    blank(&install.server().join(ARCHIVE));
    let second = install.open("");
    assert_eq!(first.models(), second.models());
    assert_eq!(first.warnings(), second.warnings());
}

#[test]
fn a_damaged_cache_is_rebuilt() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let first = install.open("");
    std::fs::write(install.cache_file(), "{\"format\":").unwrap();
    assert_eq!(install.open("").models(), first.models());
}

#[test]
fn a_changed_archive_rebuilds_it() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    assert_eq!(install.open("").models().len(), 1);
    install.pack(&[
        (r"houses\house_a.p3d", model()),
        (r"houses\house_b.p3d", model()),
    ]);
    assert_eq!(install.open("").models().len(), 2);
}

#[test]
fn a_changed_proto_rebuilds_it() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    assert_eq!(only(&install.open("")).usage, ["Village", "Town"]);
    install.write_proto("Farm");
    assert_eq!(only(&install.open("")).usage, ["Farm", "Town"]);
}

#[test]
fn a_changed_tag_file_rebuilds_it() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    assert_eq!(only(&install.open("")).category, Category::House);
    let tags = format!("[model.'{HOUSE}']\ncategory = \"hut\"\n");
    assert_eq!(only(&install.open(&tags)).category, Category::Hut);
}

#[test]
fn a_new_archive_in_a_nested_folder_rebuilds_it() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    assert_eq!(install.open("").models().len(), 1);
    pbo_pack::pack(
        &install.server(),
        "sakhal/addons/extra.pbo",
        r"DZ\structures\extra",
        &[(r"houses\house_c.p3d", model())],
    );
    assert_eq!(install.open("").models().len(), 2);
}

#[test]
fn a_catalogue_with_an_unlisted_archive_is_not_cached() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let broken = install.server().join("addons/broken.pbo");
    std::fs::write(&broken, b"no archive").unwrap();
    let catalog = install.open("");
    assert_eq!(paths(&catalog), [HOUSE]);
    assert!(
        catalog.warnings().iter().any(|w| w.contains("broken.pbo")),
        "{:?}",
        catalog.warnings()
    );
    assert!(!install.cache_file().exists());
    let said = |c: &BuildingCatalog| c.warnings().iter().any(|w| w.contains("not cached"));
    assert!(said(&catalog), "{:?}", catalog.warnings());
    std::fs::remove_file(&broken).unwrap();
    assert!(!said(&install.open("")));
}

#[test]
fn a_catalogue_with_an_unread_model_is_not_cached() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let archive = install.server().join(ARCHIVE);
    let whole = std::fs::read(&archive).unwrap();
    // the header stays, the data of the model is cut off
    std::fs::write(&archive, &whole[..whole.len() - model().len() / 2]).unwrap();
    let catalog = install.open("");
    assert_eq!(paths(&catalog), Vec::<&str>::new());
    assert_ne!(catalog.warnings(), Vec::<String>::new());
    assert!(!install.cache_file().exists());
    std::fs::write(&archive, whole).unwrap();
    assert_eq!(paths(&install.open("")), [HOUSE]);
}

#[test]
fn a_tag_without_effect_is_a_warning() {
    let small = model_bytes_with_meshes(
        Some(&collision(&[super::Block([0.0; 3], [1.0; 3])], &[])),
        None,
        [0.0; 3],
        false,
    );
    let wide = model_bytes_with_meshes(
        Some(&collision(
            &[
                super::roof(-80.0, -5.0, 80.0, 5.0),
                super::wall(-80.0, 0.0, 80.0, 0.0),
            ],
            &[],
        )),
        None,
        [0.0; 3],
        false,
    );
    let install = Install::new(&[
        (r"houses\house_a.p3d", model()),
        (r"houses\house_dam.p3d", model()),
        (r"houses\small.p3d", small),
        (r"houses\wide.p3d", wide),
    ]);
    let at = r"dz\structures\residential\houses";
    for (file, entry, reason) in [
        ("house_dam", "weight = 2", "path"),
        ("house_dam", "exclude = true", "path"),
        ("small", "category = \"hut\"", "shape"),
        ("small", "exclude = true", "shape"),
        ("wide", "weight = 2", "150 m"),
    ] {
        let catalog = install.open(&format!("[model.'{at}\\{file}.p3d']\n{entry}\n"));
        let [warning] = catalog.warnings() else {
            panic!("{file} {entry}: {:?}", catalog.warnings());
        };
        assert!(
            warning.contains(&format!("{file}.p3d")) && warning.contains(reason),
            "{warning}"
        );
    }
    let excluded = install.open(&format!("[model.'{HOUSE}']\nexclude = true\n"));
    assert_eq!(excluded.warnings(), Vec::<String>::new());
}

#[test]
fn the_number_in_the_name_gives_the_storeys() {
    let install = Install::new(&[(r"houses\house_2w03.p3d", model())]);
    let model = only(&install.open("")).clone();
    assert_eq!((model.storeys, model.category), (2, Category::House));
    let tags = format!("[model.'{}']\nstoreys = 5\n", model.path);
    assert_eq!(only(&install.open(&tags)).storeys, 5);
}

#[test]
fn a_high_hall_has_one_storey_and_a_high_office_more() {
    let high = model_bytes_with_meshes(
        Some(&collision(&super::tall_walls(10.0, None, false), &[])),
        None,
        [0.0; 3],
        false,
    );
    let install = Install::new(&[
        (r"farms\barn_a.p3d", high.clone()),
        (r"offices\office_a.p3d", high),
    ]);
    let catalog = install.open("");
    let found: Vec<_> = catalog
        .models()
        .iter()
        .map(|m| (m.category, m.storeys))
        .collect();
    assert_eq!(found, [(Category::Barn, 1), (Category::Office, 3)]);
}

#[test]
fn the_entrances_of_a_tag_are_doors_then_openings() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let way = |x: f64, kind: &str| {
        format!("{{ at = [{x:.1}, 0.0], dir = [0.0, 1.0], width = 1.0, kind = \"{kind}\" }}")
    };
    let tags = format!(
        "[model.'{HOUSE}']\nentrances = [{}, {}, {}]\n",
        way(1.0, "opening"),
        way(2.0, "door"),
        way(3.0, "door")
    );
    let catalog = install.open(&tags);
    let at: Vec<f64> = only(&catalog)
        .shape
        .entrances
        .iter()
        .map(|e| e.at.0)
        .collect();
    assert!(at == [2.0, 3.0, 1.0], "{at:?}");
}

#[test]
fn a_value_out_of_range_names_the_model_and_its_line() {
    for (entry, line) in [
        ("weight = 11", 3),
        ("storeys = 0", 3),
        (
            "entrances = [\n  { at = [0.0, 0.0], dir = [1.0, 0.0], width = 1.0 },\n  { at = [0.0, 0.0], dir = [1.0, 0.0], width = 0.0 },\n]",
            5,
        ),
    ] {
        let (at, why) = tag_error(&format!("[model.'a.p3d']\nexclude = false\n{entry}\n"));
        assert_eq!(at, line, "{entry}: {why}");
        assert!(why.contains("a.p3d"), "{why}");
    }
}

#[test]
fn a_missing_proto_is_a_warning() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    std::fs::remove_dir_all(install.server().join("mpmissions")).unwrap();
    let catalog = install.open("");
    assert!(!only(&catalog).loot);
    assert_eq!(only(&catalog).usage, Vec::<String>::new());
    assert!(
        catalog
            .warnings()
            .iter()
            .any(|w| w.contains("mapgroupproto.xml")),
        "{:?}",
        catalog.warnings()
    );
}

#[test]
fn a_missing_archive_folder_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = dir.path().join("server");
    std::fs::create_dir_all(&server).unwrap();
    let error = BuildingCatalog::open(&server, &dir.path().join("cache")).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains(&server.join("addons").display().to_string()) && text.contains("DAYZ_SERVER"),
        "{text}"
    );
}

#[test]
fn an_install_without_building_models_is_an_error() {
    let install = Install::new(&[("misc\\thing.txt", vec![1, 2, 3])]);
    let error =
        BuildingCatalog::open_with_tags(&install.server(), &install.cache(), "").unwrap_err();
    assert!(
        matches!(error, BuildingCatalogError::NoModels(_)),
        "{error}"
    );
}

#[test]
fn a_damaged_model_is_a_warning() {
    let install = Install::new(&[
        (r"houses\house_a.p3d", model()),
        (r"houses\house_broken.p3d", b"ODOL not a model".to_vec()),
    ]);
    let catalog = install.open("");
    assert_eq!(paths(&catalog), [HOUSE]);
    let [warning] = catalog.warnings() else {
        panic!("{:?}", catalog.warnings());
    };
    assert!(warning.contains("house_broken.p3d"), "{warning}");
}

#[test]
fn a_tag_wins_over_the_rule() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let tags = format!(
        "[model.'{HOUSE}']\ncategory = \"row_house\"\nstyle = \"city\"\nweight = 2.5\nstoreys = 3\n\
         entrances = [{{ at = [1.0, 3.0], dir = [0.0, 2.0], width = 1.2, sill = 0.3, stairs = true }}]\n"
    );
    let catalog = install.open(&tags);
    let model = only(&catalog);
    assert_eq!(model.category, Category::RowHouse);
    assert_eq!(model.style, Style::City);
    assert!((model.weight - 2.5).abs() < 1e-12);
    assert_eq!(model.storeys, 3);
    let [entrance] = &model.shape.entrances[..] else {
        panic!("{:?}", model.shape.entrances);
    };
    assert!((entrance.dir.1 - 1.0).abs() < 1e-12 && entrance.stairs);
    assert!(model.shape.enterable);
    let none = format!("[model.'{HOUSE}']\nentrances = []\n");
    assert!(!only(&install.open(&none)).shape.enterable);
}

#[test]
fn a_tag_gives_the_floor() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let found = only(&install.open("")).shape.clone();
    assert!(
        found
            .floor
            .is_some_and(|floor| super::close(floor, 0.1, 1e-3)),
        "{found:?}"
    );
    let tagged = only(&install.open(&format!("[model.'{HOUSE}']\nfloor = -0.4\n")))
        .shape
        .clone();
    assert!(
        tagged
            .floor
            .is_some_and(|floor| super::close(floor, -0.4, 1e-9)),
        "{tagged:?}"
    );
    assert_eq!(tagged.entrances, found.entrances);
}

#[test]
fn a_closed_block_keeps_its_entrances_for_its_front() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let found = only(&install.open("")).shape.clone();
    assert!(found.enterable && !found.entrances.is_empty());
    let closed = format!("[model.'{HOUSE}']\nenterable = false\n");
    let shape = only(&install.open(&closed)).shape.clone();
    assert!(!shape.enterable);
    assert_eq!(shape.entrances, found.entrances);
    // it also wins over what the entrances of the tag say
    for (entrances, enterable) in [
        (
            "[{ at = [1.0, 3.0], dir = [0.0, 1.0], width = 1.2 }]",
            false,
        ),
        ("[]", true),
    ] {
        let tags = format!("[model.'{HOUSE}']\nenterable = {enterable}\nentrances = {entrances}\n");
        assert_eq!(only(&install.open(&tags)).shape.enterable, enterable);
    }
}

#[test]
fn an_excluded_model_is_not_there() {
    let install = Install::new(&[
        (r"houses\house_a.p3d", model()),
        (r"houses\house_b.p3d", model()),
    ]);
    let catalog = install.open(&format!("[model.'{HOUSE}']\nexclude = true\n"));
    assert_eq!(
        paths(&catalog),
        [r"dz\structures\residential\houses\house_b.p3d"]
    );
}

#[test]
fn a_tagged_model_that_the_install_lacks_is_a_warning() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let catalog = install.open("[model.'dz\\structures\\gone.p3d']\nexclude = true\n");
    let [warning] = catalog.warnings() else {
        panic!("{:?}", catalog.warnings());
    };
    assert!(warning.contains(r"dz\structures\gone.p3d"), "{warning}");
}

#[test]
fn the_damaged_and_snow_variants_are_left_out() {
    let install = Install::new(&[
        (r"houses\house_a.p3d", model()),
        (r"houses\house_a_dam.p3d", model()),
        (r"houses\house_a_dam2.p3d", model()),
        (r"houses\house_a_snow.p3d", model()),
    ]);
    assert_eq!(paths(&install.open("")), [HOUSE]);
}

#[test]
fn an_unclear_model_is_special() {
    let install = Install::new(&[(r"misc\thing.p3d", model())]);
    let catalog = install.open("");
    assert_eq!(only(&catalog).category, Category::Special);
    assert!(!only(&catalog).loot);
}

#[test]
fn the_order_does_not_depend_on_threads() {
    // more than two chunks of 60
    let names: Vec<String> = (0..150)
        .map(|i| format!(r"houses\house_{i:03}.p3d"))
        .collect();
    let files: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), model())).collect();
    let install = Install::new(&files);
    let with = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let cache = install.dir.path().join(format!("cache{threads}"));
        pool.install(|| BuildingCatalog::open_with_tags(&install.server(), &cache, ""))
            .unwrap()
    };
    let (one, eight) = (with(1), with(8));
    assert_eq!(one.models().len(), 150);
    assert_eq!(one.models(), eight.models());
    assert!(one.models().is_sorted_by(|a, b| a.path < b.path));
}

#[test]
fn hospitals_and_stores_with_stairs_are_buildings() {
    for path in [
        r"DZ\structures\residential\medical\city_hospital.p3d",
        r"dz\structures\residential\stores\city_store_withstairs.p3d",
        r"dz/structures_bliss/residential/houses/house_1w01.p3d",
    ] {
        assert!(is_building(path), "{path}");
    }
    for path in [
        r"dz\structures\residential\platforms\platform1_stairs_30.p3d",
        r"dz\structures\industrial\pipes\pipe_small_stairs.p3d",
        r"dz\structures\industrial\misc\service_pit.p3d",
        r"dz\structures\specific\castles\castle_stairs.p3d",
        r"dz\structures\industrial\containers\container_1a.p3d",
        r"dz\structures\walls\gate.p3d",
        r"dz\structures\industrial\harbour\boathouse_pierl.p3d",
        r"dz\structures_sakhal\residential\houses\house_1.p3d",
        r"dz\structures_takistan\residential\stores\store_street1.p3d",
        r"dz\plants\tree.p3d",
        r"dz\structures\residential\houses\house_1w13_dam.p3d",
        r"dz\structures\residential\houses\house_1w13_snow.p3d",
        r"dz\structures\residential\houses\house_1w13.paa",
    ] {
        assert!(!is_building(path), "{path}");
    }
    // a dam is no damaged variant
    assert!(is_building(
        r"dz\structures\industrial\dams\dam_concrete_20.p3d"
    ));
}

#[test]
fn a_model_among_the_things_of_the_railway_is_a_building_when_a_tag_names_it() {
    let install = Install::new(&[("houses/house_a.p3d", model())]);
    pbo_pack::pack(
        &install.server(),
        "addons/structures_rail.pbo",
        r"DZ\structures\rail",
        &[
            ("houses/station.p3d", model()),
            ("houses/other.p3d", model()),
        ],
    );
    let tags = "[model.'dz\\structures\\rail\\houses\\station.p3d']\ncategory = \"station\"\n";
    let catalog =
        BuildingCatalog::open_with_tags(&install.server(), &install.cache(), tags).unwrap();
    let paths: Vec<&str> = catalog.models().iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(
        paths.contains(&r"dz\structures\rail\houses\station.p3d"),
        "{paths:?}"
    );
    assert_eq!(catalog.warnings(), Vec::<String>::new());
}

#[test]
fn houses_of_every_map_and_of_mods_are_told_by_their_path() {
    for path in [
        r"DZ\structures\residential\houses\house_1w01.p3d",
        r"\dz/structures_bliss/residential/houses/house_1w13_dam.p3d",
        r"dz\structures_sakhal\residential\tenements\tenement_medium.p3d",
        r"dz\structures_takistan\specific\palace\tajbegpalace_left.p3d",
        r"dz\structures\industrial\farms\farm_cowsheda.p3d",
        r"dz\structures\industrial\farms\barn_wood1.p3d",
        r"dz\structures\rail\houses\rail_warehouse_small.p3d",
        r"dz\structures\military\houses\mil_guardtower.p3d",
        r"dz\structures\military\airfield\airfield_servicehangar_l.p3d",
        r"dz\structures_sakhal\industrial\powerplant\geoplant_mainhall_left.p3d",
        r"dz\structures_bliss\ruins\ruin_house_1w01.p3d",
        r"some_mod\data\houses\villa_a.p3d",
        r"some_mod\big_barn.p3d",
    ] {
        assert!(is_house(path), "{path}");
    }
    for path in [
        "",
        r"dz\rocks\rock_big.p3d",
        r"dz\gear\camping\hut.p3d",
        r"dz\structures\wrecks\ships\garage_boat.p3d",
        r"dz\structures\walls\wall_barn_4.p3d",
        r"dz\structures\signs\shop\sign_shop.p3d",
        r"dz\structures\furniture\store_shelf.p3d",
        r"dz\structures\industrial\misc\misc_pallets1.p3d",
        r"dz\structures\industrial\containers\container_1a.p3d",
        r"dz\structures\industrial\power\power_transformerstation_big.p3d",
        r"dz\structures\residential\misc\misc_bench1.p3d",
        r"dz\structures\specific\hotel\hotel_damaged_rubble.p3d",
        r"dz\structures\roads\parts\asf1_25.p3d",
        r"some_mod\house_things\chair.p3d",
        r"some_mod\crushed_car.p3d",
    ] {
        assert!(!is_house(path), "{path}");
    }
}

#[test]
fn the_shipped_tag_file_parses() {
    let tags = parse_tags(include_str!("../../data/buildings.toml")).unwrap();
    assert!(!tags.models.is_empty());
    for path in tags.models.keys() {
        assert!(is_building(path) || may_be_named(path), "{path}");
    }
}

/// Every category a building can get a model of: all but `special` and palaces, which
/// are made of models of other categories. Each needs models of its own or of one of its [`neighbours`].
const CHOSEN: [Category; 23] = [
    Category::Station,
    Category::House,
    Category::RowHouse,
    Category::Apartment,
    Category::Shop,
    Category::Office,
    Category::Hotel,
    Category::Church,
    Category::Chapel,
    Category::School,
    Category::Hospital,
    Category::FireStation,
    Category::Police,
    Category::Barn,
    Category::Stable,
    Category::Greenhouse,
    Category::Workshop,
    Category::Warehouse,
    Category::Industrial,
    Category::Garage,
    Category::Shed,
    Category::Hut,
    Category::Castle,
];

#[test]
#[ignore = "needs the DayZ Server"]
fn every_category_that_is_chosen_has_a_model() {
    let server = Tools::locate().unwrap().dayz_server;
    let cache = tempfile::tempdir().unwrap();
    let catalog = BuildingCatalog::open(&server, cache.path()).unwrap();
    assert_eq!(catalog.warnings(), Vec::<String>::new());
    let has = |category: Category| {
        let mut models = catalog.models().iter();
        // nobody gets into the towers of the game's castles
        models.any(|m| {
            m.category == category
                && (m.shape.enterable || category == Category::Castle)
                && m.weight > 0.0
        })
    };
    for size in [PalaceSize::Big, PalaceSize::Small] {
        assert!(
            catalog.models().iter().any(|m| m.palace == Some(size)),
            "{size:?}"
        );
    }
    for category in CHOSEN {
        let others = neighbours(category);
        assert!(
            has(category) || others.iter().any(|other| has(*other)),
            "{category:?} has no model, and none of {others:?} has one"
        );
    }
}

fn tag_error(text: &str) -> (usize, String) {
    match parse_tags(text) {
        Err(BuildingCatalogError::Tags { line, why }) => (line, why),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unknown_category_names_the_line() {
    let (line, why) = tag_error("# one\n\n[model.'a.p3d']\ncategory = \"tower\"\n");
    assert_eq!(line, 4, "{why}");
    assert!(why.contains("tower"), "{why}");
}

#[test]
fn bad_entries_of_the_tag_file_name_the_line() {
    for (text, expected) in [
        ("[model.'a.p3d']\ncolour = \"red\"\n", 2),
        ("\n[model.'A.p3d']\n", 2),
        ("[model.'../a.p3d']\n", 1),
        ("[model.'a.p3d']\nweight = 11\n", 2),
        ("[model.'a.p3d']\nweight = nan\n", 2),
        ("[model.'a.p3d']\nstoreys = 0\n", 2),
        ("[model.'a.p3d']\nenterable = 1\n", 2),
        ("[model.'a.p3d']\nweight = 1\nfloor = 5.1\n", 3),
        ("[model.'a.p3d']\nfloor = nan\n", 2),
        ("[model.'a.p3d']\nfloor = -inf\n", 2),
        ("[model.'a.p3d']\nset = \"wood\"\n", 2),
        ("[model.'a.p3d']\nplaces = [\"moon\"]\n", 2),
        ("[model.'a.p3d']\nplaces = []\n", 2),
        ("[model.'a.p3d']\nclimate = \"wet\"\n", 2),
        ("[model.'a.p3d']\npurpose = \"tea\"\n", 2),
        (
            "[model.'a.p3d']\nentrances = [{ at = [0.0, 0.0], dir = [0.0, 0.0], width = 1.0 }]\n",
            2,
        ),
        (
            "[model.'a.p3d']\nentrances = [{ at = [inf, 0.0], dir = [1.0, 0.0], width = 1.0 }]\n",
            2,
        ),
        ("[model.'a\\b.p3d']\n[model.\"a/b.p3d\"]\n", 2),
        ("[models]\n", 1),
    ] {
        let (line, why) = tag_error(text);
        assert_eq!(line, expected, "{text:?}: {why}");
    }
}

#[test]
fn an_error_prints_the_path_as_it_is_written() {
    let (_, why) = tag_error("[model.'a\\b.p3d']\nweight = 11\n");
    assert!(why.contains(r"a\b.p3d"), "{why}");
    // but nothing that moves the cursor of a terminal
    let (_, why) = tag_error("[model.\"a\\u001Bb.p3d\"]\nweight = 11\n");
    assert!(why.contains(r"a\u{1b}b.p3d"), "{why}");
}

#[test]
fn too_many_tags_are_refused() {
    use std::fmt::Write as _;
    let mut text = String::new();
    for i in 0..5001 {
        writeln!(text, "[model.'a{i}.p3d']").unwrap();
    }
    assert!(matches!(
        parse_tags(&text),
        Err(BuildingCatalogError::TooManyTags { limit: 5000 })
    ));
}

#[test]
#[ignore = "needs the DayZ Server"]
#[expect(
    clippy::print_stdout,
    reason = "a measurement on the real install, run by hand"
)]
fn the_install_has_a_catalogue() {
    let server = Tools::locate().unwrap().dayz_server;
    let cache = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let cold = BuildingCatalog::open(&server, cache.path()).unwrap();
    let cold_time = start.elapsed();
    let start = Instant::now();
    let cached = BuildingCatalog::open(&server, cache.path()).unwrap();
    let cached_time = start.elapsed();
    assert_eq!(cold.models(), cached.models());
    assert_eq!(cold.warnings(), cached.warnings());

    let size = std::fs::metadata(cache.path().join("buildings/catalog.json"))
        .unwrap()
        .len();
    println!(
        "{} models, cold {cold_time:?}, cached {cached_time:?}, cache {size} bytes",
        cold.models().len()
    );
    let mut counts = BTreeMap::new();
    for model in cold.models() {
        *counts.entry(model.category).or_insert(0_usize) += 1;
    }
    println!("{counts:?}");
    println!("{} warnings", cold.warnings().len());
    for warning in cold.warnings() {
        println!("  {warning}");
    }
    let mut special: Vec<&BuildingModel> = cold
        .models()
        .iter()
        .filter(|m| m.category == Category::Special)
        .collect();
    let area = |m: &BuildingModel| 4.0 * m.shape.rect.half.0 * m.shape.rect.half.1;
    special.sort_by(|a, b| area(b).total_cmp(&area(a)));
    for model in special.iter().take(30) {
        println!(
            "  special {:6.0} m2, {} entrances, {}",
            area(model),
            model.shape.entrances.len(),
            model.path
        );
    }
    for model in cold.models() {
        println!(
            "M {:?} {} {} {:.1} {:.0}",
            model.category,
            model.path,
            model.storeys,
            model.shape.height,
            area(model)
        );
    }
}

#[test]
fn the_shipped_tag_file_names_the_castles_and_the_palaces() {
    let tags = parse_tags(include_str!("../../data/buildings.toml")).unwrap();
    let named = |wanted: &dyn Fn(&naves_export::building_catalog::Tag) -> bool| {
        tags.models
            .iter()
            .filter(|(_, tag)| wanted(tag))
            .map(|(path, _)| path.rsplit('\\').next().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        named(&|t| t.category == Some(Category::Castle)),
        [
            "castle_bergfrit.p3d",
            "castle_bergfrit2.p3d",
            "castle_donjon.p3d"
        ]
    );
    assert_eq!(
        named(&|t| t.palace == Some(PalaceSize::Big)),
        ["houseblock_2f8.p3d", "houseblock_2f9.p3d"]
    );
    assert_eq!(
        named(&|t| t.palace == Some(PalaceSize::Small)),
        ["house_2b03.p3d"]
    );
}

#[test]
fn the_prison_is_never_a_palace() {
    let tags = parse_tags(include_str!("../../data/buildings.toml")).unwrap();
    for (path, tag) in &tags.models {
        if path.contains("prison") || path.contains("tajbeg") || path.contains("castle") {
            assert_eq!(tag.palace, None, "{path}");
        }
    }
}

#[test]
fn the_palace_of_a_tag_is_in_the_catalogue() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    assert_eq!(only(&install.open("")).palace, None);
    let tags = format!("[model.'{HOUSE}']\npalace = \"small\"\n");
    let catalog = install.open(&tags);
    assert_eq!(only(&catalog).palace, Some(PalaceSize::Small));
    assert_eq!(only(&catalog).category, Category::House);
    let bad = format!("[model.'{HOUSE}']\npalace = \"huge\"\n");
    assert!(matches!(
        parse_tags(&bad),
        Err(BuildingCatalogError::Tags { line: 2, .. })
    ));
}

#[test]
fn the_look_and_the_place_of_a_tag_are_in_the_catalogue() {
    let install = Install::new(&[(r"houses\house_a.p3d", model())]);
    let plain = install.open("");
    assert_eq!(only(&plain).set, None);
    assert_eq!(only(&plain).places, []);
    assert_eq!(only(&plain).climate, None);
    assert_eq!(only(&plain).purpose, None);
    let tags = format!(
        "[model.'{HOUSE}']\nset = \"red_roof\"\nplaces = [\"mountain\", \"forest\", \"mountain\"]\n\
         climate = \"dry\"\npurpose = \"fuel\"\n"
    );
    let catalog = install.open(&tags);
    let model = only(&catalog);
    assert_eq!(model.set, Some(HouseSet::RedRoof));
    // in one order, each once
    assert_eq!(model.places, [PlaceKind::Forest, PlaceKind::Mountain]);
    assert_eq!(model.climate, Some(ModelClimate::Dry));
    assert_eq!(model.purpose, Some(Purpose::Fuel));
}

#[test]
fn every_set_has_models_and_the_models_of_one_thing_are_no_house() {
    let tags = parse_tags(include_str!("../../data/buildings.toml")).unwrap();
    for set in [
        HouseSet::Timber,
        HouseSet::Painted,
        HouseSet::RedRoof,
        HouseSet::Masonry,
        HouseSet::TownA,
        HouseSet::TownB,
        HouseSet::TownC,
        HouseSet::TownD,
    ] {
        let models = tags.models.values().filter(|tag| tag.set == Some(set));
        assert!(models.count() >= 3, "{}", set.id());
    }
    for (path, tag) in &tags.models {
        assert!(tag.set.is_none() || tag.purpose.is_none(), "{path}");
        // the huts of a holiday camp stand in the open only (maintainer: no hunting cabins in towns)
        if path.contains("camp_house") {
            assert!(!tag.places.is_empty(), "{path}");
            assert!(!tag.places.contains(&PlaceKind::Village), "{path}");
            assert!(!tag.places.contains(&PlaceKind::Town), "{path}");
        }
    }
}

#[test]
fn a_dry_map_has_the_houses_of_nasdara_and_no_other_map_has() {
    let tags = parse_tags(include_str!("../../data/buildings.toml")).unwrap();
    for (path, tag) in &tags.models {
        if path.contains("structures_takistan") {
            assert_eq!(tag.climate, Some(ModelClimate::Dry), "{path}");
        }
        // the houses of a dry country, and only where these have no size the plain town houses
        let expected = match tag.set {
            None => continue,
            Some(HouseSet::TownD) => Some(ModelClimate::Dry),
            Some(HouseSet::TownC) => None,
            Some(_) => Some(ModelClimate::Temperate),
        };
        assert_eq!(tag.climate, expected, "{path}");
    }
}

#[test]
fn the_archive_of_another_climate_is_not_missed() {
    let install = Install::new(&[("houses/house_a.p3d", model())]);
    let tags = "[model.'dz\\structures\\residential\\houses\\house_a.p3d']\nclimate = \"dry\"\n";
    let other = tempfile::tempdir().unwrap();
    pbo_pack::pack(
        other.path(),
        "addons/structures_other.pbo",
        r"DZ\structures\other",
        &[("houses/other.p3d", model())],
    );
    let told = |climate| {
        let mut catalog = install.open(tags);
        let told = catalog.keep_installed(other.path(), climate);
        assert_eq!(catalog.models(), []);
        told.len()
    };
    assert_eq!(told(Climate::Temperate), 0);
    assert_eq!(told(Climate::Cold), 0);
    assert_eq!(told(Climate::Dry), 1);
}

#[test]
fn a_model_cannot_be_tagged_a_palace() {
    let (line, why) = tag_error("# one\n[model.'a.p3d']\ncategory = \"palace\"\n");
    assert_eq!(line, 3, "{why}");
    assert!(why.contains("`palace = \"big\"`"), "{why}");
}

#[test]
fn a_model_whose_archive_the_install_has_not_is_left_out() {
    // the catalogue is read from the server install, the files of the models are copied into the world from the game
    // install: an archive that went there leaves its models unusable
    let install = Install::new(&[("houses/house_a.p3d", model())]);
    let mut catalog = BuildingCatalog::open(&install.server(), &install.cache()).unwrap();
    assert_eq!(catalog.models().len(), 1);
    // the install has its archive, and one without any archive or without a folder at all leaves nothing out: a
    // generation of the map alone needs no game install
    assert_eq!(
        catalog.keep_installed(&install.server(), Climate::Temperate),
        Vec::<String>::new()
    );
    let bare = tempfile::tempdir().unwrap();
    assert_eq!(
        catalog.keep_installed(bare.path(), Climate::Temperate),
        Vec::<String>::new()
    );
    assert_eq!(
        catalog.keep_installed(&bare.path().join("nowhere"), Climate::Temperate),
        Vec::<String>::new()
    );
    assert_eq!(catalog.models().len(), 1);
    // another archive and not this one: the model is left out, and the warning names the archive, once
    pbo_pack::pack(
        bare.path(),
        "addons/structures_other.pbo",
        r"DZ\structures\other",
        &[("houses/other.p3d", model())],
    );
    let told = catalog.keep_installed(bare.path(), Climate::Temperate);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("structures_residential.pbo"), "{told:?}");
    assert!(told[0].contains("one model"), "{told:?}");
    assert_eq!(catalog.models(), []);
    // and what is left is left: the second run has nothing to say
    assert_eq!(
        catalog.keep_installed(bare.path(), Climate::Temperate),
        Vec::<String>::new()
    );
}
