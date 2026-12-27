// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
//
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The building stage in the build: with the switch off the build is the one without it, and with nothing to build no
//! catalogue is read.
//!
//! The models, the plan and the placing have their tests in `crates/naves-core/tests/buildings_*.rs`; here the stage is
//! only as far as the build reaches it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

#[path = "building_models/mod.rs"]
mod building_models;
mod osm_map;
#[path = "pbo_pack/mod.rs"]
mod pbo_pack;

use building_models::{FLOOR, collision, door, roadway, wall, walls};
use naves_formats::odol::synthetic::model_bytes_with_meshes;

use std::path::{Path, PathBuf};

use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::ObjectId;
use naves_core::project::Project;
use naves_export::build::build_with;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::testing::FakeEnv;
use naves_formats::wrp8::EditableWorld;
use osm_map::{CENTRE, FLAT_M, MAP_M, dem, lat_of, lon_of, pbf};

/// The model the build would give the house of the test map.
const HOUSE_MODEL: &str = r"dz\structures\residential\houses\house_a.p3d";
/// The house of the test map, 10 m by 6 m around this place.
const HOUSE: (f64, f64) = (480.0, 380.0);

/// What the OpenStreetMap data of a test map has.
#[derive(Clone, Copy)]
struct Opts {
    /// A road from west to east at 100 m, and a lane from it to the farm.
    road: bool,
    /// Three buildings at a farm, and a driveway to the first of them.
    buildings: bool,
    osm: bool,
}

/// The archive of the buildings of the test install, and its prefix.
const ARCHIVE: &str = "addons/structures_residential.pbo";
const PREFIX: &str = r"DZ\structures\residential";
/// The three models the catalogue of the test install has, as the build names them.
const HOUSE_PATH: &str = r"dz\structures\residential\houses\house_a.p3d";
const BARN_PATH: &str = r"dz\structures\residential\barn\barn_a.p3d";
const SHED_PATH: &str = r"dz\structures\residential\shed\shed_a.p3d";

const ALL: Opts = Opts {
    road: true,
    buildings: true,
    osm: true,
};

/// The four corners of a building of 10 m by 6 m around a place.
fn corners((x, y): (f64, f64)) -> [(f64, f64); 4] {
    [
        (x - 5.0, y - 3.0),
        (x + 5.0, y - 3.0),
        (x + 5.0, y + 3.0),
        (x - 5.0, y + 3.0),
    ]
}

/// The three buildings of the farm, each with the tag of what it is.
const FARM: [(f64, f64, &str); 3] = [
    (480.0, 380.0, "house"),
    (500.0, 380.0, "barn"),
    (520.0, 380.0, "shed"),
];

fn project(proj: &Path, opts: Opts) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/flat.tif"), dem(0.0, FLAT_M)).unwrap();
    let mut nodes = Vec::new();
    let mut ways = Vec::new();
    let mut put = |id: i64, x: f64, y: f64| nodes.push((id, lat_of(y), lon_of(x)));
    if opts.road {
        put(50, 100.0, 100.0);
        put(51, 900.0, 100.0);
        ways.push((10, vec![50, 51], vec![("highway", "tertiary")]));
        // the lane of the farm: a service road that ends there
        put(60, 500.0, 100.0);
        put(61, 500.0, 340.0);
        ways.push((11, vec![60, 61], vec![("highway", "service")]));
    }
    if opts.buildings {
        for (i, (x, y, what)) in FARM.iter().enumerate() {
            let first = 100 + 10 * i64::try_from(i).unwrap();
            for (k, (px, py)) in corners((*x, *y)).into_iter().enumerate() {
                put(first + i64::try_from(k).unwrap(), px, py);
            }
            // the ring closes at its first node
            let ring: Vec<i64> = (0..4).map(|k| first + k).chain([first]).collect();
            ways.push((
                20 + i64::try_from(i).unwrap(),
                ring,
                vec![("building", *what)],
            ));
        }
        // a driveway from the lane to the house
        put(200, 480.0, 340.0);
        put(201, 480.0, 377.0);
        ways.push((
            40,
            vec![200, 201],
            vec![("highway", "service"), ("service", "driveway")],
        ));
    }
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/flat.tif".into()];
    if opts.osm {
        std::fs::write(proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
        p.sources.osm = vec!["osm/map.osm.pbf".into()];
    }
    p.save(proj).unwrap();
    if opts.osm {
        naves_export::osm_import::import(proj, &p, false).unwrap();
    }
    p
}

struct Map {
    _dir: tempfile::TempDir,
    env: FakeEnv,
    proj: PathBuf,
}

impl Map {
    /// The fake tools and the project, and no building archive: an install that has none.
    fn new(opts: Opts) -> Map {
        let dir = tempfile::tempdir().unwrap();
        let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        project(&proj, opts);
        Map {
            _dir: dir,
            env,
            proj,
        }
    }

    fn generate(&self, stages: Stages) -> Generated {
        let p = Project::load(&self.proj).unwrap();
        generate_with(&self.proj, &p, &self.env.tools(), stages, &|_| {}).unwrap()
    }

    fn build(&self, stages: Stages) {
        build_with(&self.proj, &self.env.tools(), stages, &|_| {}).unwrap();
    }

    fn staged(&self, name: &str) -> Vec<u8> {
        std::fs::read(
            self.proj
                .join("build/staging/P/naves/worlds/test")
                .join(name),
        )
        .unwrap()
    }

    /// The models of the world file, in its order.
    fn world_models(&self) -> Vec<String> {
        EditableWorld::read(&mut &self.staged("test.wrp")[..])
            .unwrap()
            .objects
            .into_iter()
            .map(|object| object.model)
            .collect()
    }

    fn report(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.proj.join("build/report.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// The geo position of a place in map metres, by the projection of the map.
    fn geo(&self, x: f64, y: f64) -> (f64, f64) {
        MapGeo::new(&Project::load(&self.proj).unwrap())
            .unwrap()
            .to_geo(x, y)
            .unwrap()
    }

    /// Puts the building models of the test install into its archive, and the loot of their classes beside it.
    fn with_buildings(&self) {
        let house = model_bytes_with_meshes(
            Some(&collision(
                &walls(false),
                &[("doors1", door(0.0, -3.0, 0.1))],
            )),
            roadway(&[FLOOR]).as_ref(),
            [0.0; 3],
            false,
        );
        let barn = model_bytes_with_meshes(
            Some(&collision(&walls(false), &[])),
            roadway(&[FLOOR]).as_ref(),
            [0.0; 3],
            false,
        );
        // a shed of 8 m by 5 m, its way in on the south side
        let shed_walls = [
            wall(-4.0, -2.5, -4.0, 2.5),
            wall(4.0, -2.5, 4.0, 2.5),
            wall(-4.0, -2.5, -0.6, -2.5),
            wall(0.6, -2.5, 4.0, -2.5),
            wall(-4.0, 2.5, 4.0, 2.5),
        ];
        let shed = model_bytes_with_meshes(
            Some(&collision(&shed_walls, &[("doors1", door(0.0, -2.5, 0.1))])),
            roadway(&[[-3.9, -2.4, 3.9, 2.4, 0.1]]).as_ref(),
            [0.0; 3],
            false,
        );
        // the archive is in the server install, where the catalogue reads it, and in the client's, which is where the
        // game has the files and binarize takes them from
        let client = self.env.steam.join("steamapps/common/DayZ");
        for root in [&self.env.server, &client] {
            pbo_pack::pack(
                root,
                ARCHIVE,
                PREFIX,
                &[
                    ("houses/house_a.p3d", house.clone()),
                    ("barn/barn_a.p3d", barn.clone()),
                    ("shed/shed_a.p3d", shed.clone()),
                ],
            );
        }
        let folder = self.env.server.join("mpmissions/dayzOffline.enoch");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("mapgroupproto.xml"),
            "<?xml version=\"1.0\"?><prototype>\
             <group name=\"Land_House_A\" lootmax=\"2\"><usage name=\"Village\"/></group>\
             <group name=\"Land_Barn_A\" lootmax=\"2\"><usage name=\"Farm\"/></group>\
             </prototype>",
        )
        .unwrap();
    }

    /// Writes an edit of the house of the test map to `edits/objects.toml`, pinned the way the build would have it.
    fn edit_house(&self, action: ObjectAction) {
        let id: ObjectId = "building/way/20/0".parse().unwrap();
        let mut edits = ObjectEdits::load(&self.proj).unwrap();
        edits
            .set_object_edit(NewObjectEdit {
                object: id,
                generated_model: HOUSE_MODEL.to_string(),
                generated_at: self.geo(HOUSE.0, HOUSE.1),
                generated_yaw_deg: 0.0,
                edit: action,
                by: By::User,
            })
            .unwrap();
        edits.save(&self.proj).unwrap();
    }
}

/// The stages of a build without plants, with the buildings as `buildings` says.
fn stages(buildings: bool) -> Stages {
    Stages {
        buildings,
        ..Stages::NO_PLANTS
    }
}

/// Whether a list of models holds a building of the game's houses.
fn has_a_house(models: &[String]) -> bool {
    models.iter().any(|model| model.contains("\\house_"))
}

#[test]
fn switched_off_the_world_is_the_one_without_the_buildings() {
    assert!(!Stages::default().buildings, "the switch is off");
    let with = Map::new(ALL);
    let without = Map::new(Opts {
        buildings: false,
        ..ALL
    });
    with.build(stages(false));
    without.build(stages(false));
    // the buildings of OpenStreetMap reach nothing of the world while the stage is off
    assert_eq!(with.world_models(), without.world_models());
    assert_eq!(with.staged("test.wrp"), without.staged("test.wrp"));
    assert_eq!(with.staged("config.cpp"), without.staged("config.cpp"));
    assert!(!has_a_house(&with.world_models()));
    assert!(
        with.report().get("buildings").is_none(),
        "{}",
        with.report()
    );
    assert!(
        !String::from_utf8(with.staged("config.cpp"))
            .unwrap()
            .contains("structures_residential")
    );
    // and the same project built twice gives the same files
    let (world, config, report) = (
        with.staged("test.wrp"),
        with.staged("config.cpp"),
        with.report(),
    );
    with.build(stages(false));
    assert_eq!(with.staged("test.wrp"), world);
    assert_eq!(with.staged("config.cpp"), config);
    assert_eq!(with.report(), report);
    let generated = with.generate(stages(false));
    assert!(generated.buildings.is_none());
    assert!(
        !generated
            .objects
            .iter()
            .any(|object| object.model.contains("\\house_"))
    );
}

#[test]
fn disabled_in_the_project_is_like_switched_off() {
    let with = Map::new(ALL);
    with.build(stages(false));
    let (world, config, report) = (
        with.staged("test.wrp"),
        with.staged("config.cpp"),
        with.report(),
    );
    // the switch on, the project's own off: no catalogue is opened. The install has no building archive, and opening
    // one would fail here, so a build that passes says that none was read
    let mut project = Project::load(&with.proj).unwrap();
    project.buildings.enabled = false;
    project.save(&with.proj).unwrap();
    with.build(stages(true));
    assert_eq!(with.staged("test.wrp"), world);
    assert_eq!(with.staged("config.cpp"), config);
    assert_eq!(with.report(), report);
    let generated = with.generate(stages(true));
    assert!(generated.buildings.is_none());
}

#[test]
fn without_a_building_no_catalogue_is_read() {
    // a map without a building on it, on an install without building archives: the build passes, because the stage has
    // nothing to do and reads no model of the game
    let map = Map::new(Opts {
        buildings: false,
        ..ALL
    });
    map.build(stages(true));
    assert!(!has_a_house(&map.world_models()));
    assert!(map.report().get("buildings").is_none());
    assert!(map.generate(stages(true)).buildings.is_none());
    // and a map without OpenStreetMap data at all
    let none = Map::new(Opts { osm: false, ..ALL });
    none.build(stages(true));
    assert!(none.generate(stages(true)).buildings.is_none());
}

#[test]
fn edits_wait_while_the_stage_is_off() {
    let map = Map::new(ALL);
    map.build(stages(false));
    let (world, objects) = (
        map.staged("test.wrp"),
        map.report()["roads"]["pieces"].clone(),
    );
    map.edit_house(ObjectAction::Deleted);
    let before = std::fs::read_to_string(map.proj.join("edits/objects.toml")).unwrap();
    map.build(stages(false));
    // the edit waits in its file, and nothing of it reaches the world
    assert_eq!(
        std::fs::read_to_string(map.proj.join("edits/objects.toml")).unwrap(),
        before
    );
    assert_eq!(map.staged("test.wrp"), world);
    assert!(!has_a_house(&map.world_models()));
    assert_eq!(map.report()["roads"]["pieces"], objects);
    let generated = map.generate(stages(false));
    assert!(
        generated
            .warnings
            .iter()
            .any(|line| line.contains("wait until buildings are built")),
        "{:?}",
        generated.warnings
    );
}

#[test]
fn a_farm_stands_on_the_map() {
    let map = Map::new(ALL);
    map.with_buildings();
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    assert_eq!(stage.read, 3, "three buildings in OpenStreetMap");
    assert_eq!(
        stage.skipped,
        naves_core::buildings::SkippedSites::default()
    );
    assert_eq!(stage.chosen, 3, "{:?}", stage.dropped);
    assert_eq!(stage.buildings.len(), 3, "{:?}", stage.dropped);
    assert!(stage.faults.is_empty(), "{:?}", stage.faults);
    // one model of each category, as the tags of the buildings say
    let models: Vec<&str> = stage
        .buildings
        .iter()
        .map(|building| building.model.as_str())
        .collect();
    assert!(models.contains(&HOUSE_PATH), "{models:?}");
    assert!(models.contains(&BARN_PATH), "{models:?}");
    assert!(models.contains(&SHED_PATH), "{models:?}");
    // every one stands on the flat ground and keeps its real size
    for building in &stage.buildings {
        assert!(
            (building.zero_m - f64::from(FLAT_M)).abs() < 0.3,
            "{building:?}"
        );
        assert_eq!(
            building.yaw % std::f64::consts::FRAC_PI_2,
            building.yaw % std::f64::consts::FRAC_PI_2
        );
    }
    // they are objects of the world, with an id of their own
    let house: Vec<_> = generated
        .objects
        .iter()
        .filter(|object| object.model == HOUSE_PATH)
        .collect();
    let [house] = &house[..] else {
        panic!("one house: {house:?}");
    };
    let id = house.id.as_ref().expect("the object has its id");
    assert_eq!(id.preset, "building", "{id:?}");
    assert!(generated.footprints.len() > generated.objects.len() - 1);
    // the house stands in the world file, as the object the build gave it
    map.build(stages(true));
    assert!(map.world_models().iter().any(|model| model == HOUSE_PATH),);
}

#[test]
fn a_map_without_roads_gets_its_house() {
    // three buildings and no road at all: the map is no map with a road network, whatever the buildings are
    let map = Map::new(Opts { road: false, ..ALL });
    map.with_buildings();
    map.build(stages(true));
    let config = String::from_utf8(map.staged("config.cpp")).unwrap();
    assert!(map.world_models().iter().any(|model| model == HOUSE_PATH));
    assert!(!config.contains("DZ_Structures_Roads"), "{config}");
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    assert_eq!(stage.buildings.len(), 3, "{:?}", stage.dropped);
}

#[test]
fn the_lane_of_the_farm_is_gravel() {
    let map = Map::new(ALL);
    map.with_buildings();
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    // the service road that ends at the farm is gravel, and told as the rule `farm_road`
    let farm_road = stage
        .changed_roads
        .iter()
        .find(|changed| changed.road == "osm/way/11")
        .unwrap_or_else(|| panic!("{:?}", stage.changed_roads));
    let metres = farm_road.rules.get("farm_road").copied().unwrap_or(0.0);
    assert!(metres > 100.0, "{farm_road:?}");
    // and the graph the roads are placed from has it as gravel
    let gravel = stage
        .changes
        .stretches
        .values()
        .filter(|change| change.gravel == Some(naves_core::buildings::network::RoadRule::FarmRoad))
        .count();
    assert_eq!(gravel, 1, "{:?}", stage.changes);
}

#[test]
fn two_builds_are_equal() {
    let map = Map::new(ALL);
    map.with_buildings();
    let build = |threads: usize| {
        map.build(Stages {
            threads: Some(threads),
            ..stages(true)
        });
        (
            map.staged("test.wrp"),
            map.staged("config.cpp"),
            map.report(),
        )
    };
    let one = build(1);
    let eight = build(8);
    assert_eq!(one, eight);
}
