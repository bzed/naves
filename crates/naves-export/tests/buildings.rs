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

use building_models::{Block, FLOOR, collision, door, roadway, roof, wall, walls};
use naves_formats::odol::synthetic::model_bytes_with_meshes;

use std::path::{Path, PathBuf};

use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;
use naves_core::buildings::{BuildingId, DropReason, GroupKind};
use naves_core::catalog::Family;
use naves_core::edits::{
    By, Height, HeightMode, NewModel, NewObjectEdit, NewShape, ObjectAction, ObjectEdits,
    ShapeKind, Stage, TerrainEdits,
};
use naves_core::flat::{Rect, push, segment_distance};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{ObjectId, PlacedObject};
use naves_core::power::wires::{WIRE, WIRE_MAIN};
use naves_core::project::Project;
use naves_core::stop::Stop;
use naves_core::surface::SurfaceClass;
use naves_core::validate::Rule;
use naves_core::vegetation::tags::{SHIPPED_TAGS, read_tags};
use naves_export::build::{BuildError, build_with};
use naves_export::generate::{Generated, Stages, generate_until, generate_with};
use naves_export::testing::{FakeEnv, SYNTHETIC_CENTRE};
use naves_formats::odol::synthetic::model_bytes;
use naves_formats::wrp8::{EditableWorld, WorldObject};
use osm_map::{CENTRE, FLAT_M, MAP_M, dem, lat_of, lon_of, pbf};

/// The model the build would give the house of the test map.
const HOUSE_MODEL: &str = r"dz\structures\residential\houses\house_a.p3d";
/// The house of the test map, 10 m by 6 m around this place.
const HOUSE: (f64, f64) = (480.0, 380.0);

/// What the OpenStreetMap data of a test map has.
#[derive(Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "switches of a test map")]
struct Opts {
    /// A road from west to east at 100 m, and a lane from it to the farm.
    road: bool,
    /// Three buildings at a farm, a driveway to the first of them and one that serves nothing.
    buildings: bool,
    osm: bool,
    /// A railway from south to north at 700 m.
    rail: bool,
    /// A forest over the farm, with a church in it that the plan drops, and the density that plants it.
    forest: bool,
    /// A `minor_line` of poles from west to east through the farm at 380 m.
    line: bool,
    /// A hotel of 8 m by 8 m and 8 m high on the line of the poles, west of the farm: no wire can keep a metre above
    /// its roof.
    tower: bool,
    /// One more single house at the far corner of the map, 644 m from the farm.
    far_house: bool,
    /// A town of 62 buildings beside a street of its own, with sheds behind its northern houses.
    town: bool,
    /// Metres of rise per metre towards the east, in the DEM.
    slope: f64,
}

/// The archive of the buildings of the test install: in the server install's folder, and in the client's, which
/// spells `Addons` with a capital letter and is where the `CfgPatches` of an archive is read.
const ARCHIVE: &str = "addons/structures_residential.pbo";
const CLIENT_ARCHIVE: &str = "Addons/structures_residential.pbo";
const PREFIX: &str = r"DZ\structures\residential";
/// The `CfgPatches` class of that archive: what the world's `requiredAddons` names.
const ADDON: &str = "DZ_Structures_Residential";
/// The `config.cpp` of that archive.
const PATCHES: &str =
    "class CfgPatches { class DZ_Structures_Residential { requiredAddons[] = {}; }; };\n";
/// The bounding centre of the shed in its author's coordinates: off the zero, as the models of the game have it.
const SHED_CENTRE: [f32; 3] = [0.3, 0.0, 0.4];
/// The three models the catalogue of the test install has, as the build names them.
const HOUSE_PATH: &str = r"dz\structures\residential\houses\house_a.p3d";
const BARN_PATH: &str = r"dz\structures\residential\barn\barn_a.p3d";
const SHED_PATH: &str = r"dz\structures\residential\shed\shed_a.p3d";
/// The tall model of the hotel, which no wire can clear.
const TOWER_PATH: &str = r"dz\structures\residential\hotel\hotel_a.p3d";

/// A second archive of buildings of the test install, in its server folder and in the client's, with another model of
/// each kind the farm has: the build falls back to them when the first archive is gone. It has a prefix of its own, as
/// the game mounts one archive per prefix and a second one below the prefix of the first would stand no model.
const SECOND_ARCHIVE: &str = "addons/structures_residential2.pbo";
const SECOND_CLIENT_ARCHIVE: &str = "Addons/structures_residential2.pbo";
const SECOND_PREFIX: &str = r"DZ\structures\residential2";
const SECOND_ADDON: &str = "DZ_Structures_Residential2";
const SECOND_PATCHES: &str =
    "class CfgPatches { class DZ_Structures_Residential2 { requiredAddons[] = {}; }; };\n";
/// The models of that archive: a house of 11 m by 5.5 m, which fits the house of the test map, and a barn and a shed.
const SECOND_HOUSE_PATH: &str = r"dz\structures\residential2\residential\houses\house_b.p3d";
const SECOND_BARN_PATH: &str = r"dz\structures\residential2\residential\barn\barn_b.p3d";
const SECOND_SHED_PATH: &str = r"dz\structures\residential2\residential\shed\shed_b.p3d";

const ALL: Opts = Opts {
    road: true,
    buildings: true,
    osm: true,
    rail: false,
    forest: false,
    line: false,
    tower: false,
    far_house: false,
    town: false,
    slope: 0.0,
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

/// Where the power line of the test map turns, in map metres: a site of the bend, inside the house of the farm. The
/// projection moves a place a little, so the test reads the site here and not in the way's own metres.
const LINE_TURN: (f64, f64) = (477.0, 378.0);

/// Where the driveway of the farm ends in OpenStreetMap: in the middle of the house, which stands around 380 m.
const DRIVEWAY_END: (f64, f64) = (480.0, 381.0);

/// The ring of the hotel of 8 m by 8 m around 450 m east and 379 m north, in the way of the line of the poles.
const TOWER_RING: [(f64, f64); 4] = [
    (446.0, 375.0),
    (454.0, 375.0),
    (454.0, 383.0),
    (446.0, 383.0),
];

/// The three buildings of the farm, each with the tag of what it is.
const FARM: [(f64, f64, &str); 3] = [
    (480.0, 380.0, "house"),
    (500.0, 380.0, "barn"),
    (520.0, 380.0, "shed"),
];

#[expect(
    clippy::too_many_lines,
    reason = "the test map in one piece, so that what every map looks like is read top to bottom"
)]
#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    reason = "a fixture: the ids and the metres are small and the casts are meant"
)]
fn project(proj: &Path, opts: Opts) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/flat.tif"), dem(opts.slope, FLAT_M)).unwrap();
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
            // the shed stands turned, so that a world file's position and turn of it can be read back
            let (sin, cos) = if *what == "shed" {
                30.0_f64.to_radians().sin_cos()
            } else {
                (0.0, 1.0)
            };
            for (k, (px, py)) in corners((*x, *y)).into_iter().enumerate() {
                let (dx, dy) = (px - x, py - y);
                put(
                    first + i64::try_from(k).unwrap(),
                    x + dx * cos - dy * sin,
                    y + dx * sin + dy * cos,
                );
            }
            // the ring closes at its first node
            let ring: Vec<i64> = (0..4).map(|k| first + k).chain([first]).collect();
            ways.push((
                20 + i64::try_from(i).unwrap(),
                ring,
                vec![("building", *what)],
            ));
        }
        // a driveway from the lane into the house, as OpenStreetMap draws it: up to the middle of the building
        put(200, 480.0, 340.0);
        put(201, 480.0, 381.0);
        ways.push((
            40,
            vec![200, 201],
            vec![("highway", "service"), ("service", "driveway")],
        ));
        // a driveway beside the road that serves no building: the plan removes it whole
        put(210, 300.0, 140.0);
        put(211, 300.0, 200.0);
        ways.push((
            41,
            vec![210, 211],
            vec![("highway", "service"), ("service", "driveway")],
        ));
    }
    if opts.tower {
        // a hotel under the line of the poles, between the first pole and the turn
        for (i, (x, y)) in TOWER_RING.into_iter().enumerate() {
            put(340 + i64::try_from(i).unwrap(), x, y);
        }
        ways.push((
            64,
            vec![340, 341, 342, 343, 340],
            vec![("building", "hotel")],
        ));
    }
    if opts.far_house {
        // one more single house at the far corner of the map, 644 m from the farm
        for (i, (x, y)) in corners((100.0, 900.0)).into_iter().enumerate() {
            put(400 + i64::try_from(i).unwrap(), x, y);
        }
        ways.push((
            80,
            vec![400, 401, 402, 403, 400],
            vec![("building", "house")],
        ));
    }
    if opts.town {
        // a street of its own from west to east, 26 houses on either side, and a shed behind every eleventh of them
        put(1000, 150.0, 650.0);
        put(1001, 880.0, 650.0);
        ways.push((70, vec![1000, 1001], vec![("highway", "residential")]));
        for i in 0..26_i64 {
            let east = 170.0 + 25.0 * i as f64;
            for (row, north, first) in [
                (100 + i, 666.0, 1100 + 10 * i),
                (200 + i, 634.0, 2000 + 10 * i),
            ] {
                for (k, (px, py)) in corners((east, north)).into_iter().enumerate() {
                    put(first + k as i64, px, py);
                }
                let ring: Vec<i64> = (0..4).map(|k| first + k).chain([first]).collect();
                ways.push((row, ring, vec![("building", "house")]));
            }
        }
        for i in 0..10_i64 {
            let east = 195.0 + 75.0 * i as f64;
            let first = 3000 + 10 * i;
            for (k, (px, py)) in corners((east, 682.0)).into_iter().enumerate() {
                put(first + k as i64, px, py);
            }
            let ring: Vec<i64> = (0..4).map(|k| first + k).chain([first]).collect();
            ways.push((300 + i, ring, vec![("building", "shed")]));
        }
    }
    if opts.rail {
        put(300, 700.0, 100.0);
        put(301, 700.0, 900.0);
        ways.push((60, vec![300, 301], vec![("railway", "rail")]));
    }
    if opts.forest {
        // a forest over the farm, and a church of 40 m by 30 m in it, which no model is for
        for (i, (x, y)) in [
            (420.0, 300.0),
            (600.0, 300.0),
            (600.0, 460.0),
            (420.0, 460.0),
        ]
        .into_iter()
        .enumerate()
        {
            put(310 + i64::try_from(i).unwrap(), x, y);
        }
        ways.push((
            61,
            vec![310, 311, 312, 313, 310],
            vec![("landuse", "forest")],
        ));
        for (i, (x, y)) in church().into_iter().enumerate() {
            put(320 + i64::try_from(i).unwrap(), x, y);
        }
        ways.push((
            62,
            vec![320, 321, 322, 323, 320],
            vec![("building", "church"), ("name", "St. Nepomuk")],
        ));
        // a second church, told by its address rather than by a name
        for (i, (x, y)) in chapel().into_iter().enumerate() {
            put(325 + i64::try_from(i).unwrap(), x, y);
        }
        ways.push((
            65,
            vec![325, 326, 327, 328, 325],
            vec![
                ("building", "church"),
                ("addr:street", "Kirchgasse"),
                ("addr:housenumber", "7"),
            ],
        ));
    }
    if opts.line {
        // the line turns at a site of the house of the farm, and goes on south of the barn and the shed: a pole is a
        // site of a bend, so what keeps the house's ground free has to move it out
        put(330, 420.0, 380.0);
        put(331, LINE_TURN.0, LINE_TURN.1);
        put(332, 620.0, 392.0);
        ways.push((63, vec![330, 331, 332], vec![("power", "minor_line")]));
    }
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    if opts.forest {
        // a forest of this density is planted without a tree cover file
        p.vegetation.density = 0.6;
    }
    if opts.town {
        // the most a town may cover of its built-up ground, so that most of its houses stay
        p.buildings.density = 0.4;
    }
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

/// The models of the houses of the test install, their archive's `config.cpp` and the way in of each.
fn house_archive() -> Vec<(&'static str, Vec<u8>)> {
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
        SHED_CENTRE,
        false,
    );
    // a hotel of 8 m by 8 m, 8 m high: no wire keeps a metre above its roof
    let hotel_walls = [
        Block([-4.1, -1.0, -4.1], [-3.9, 8.0, 4.1]),
        Block([3.9, -1.0, -4.1], [4.1, 8.0, 4.1]),
        Block([-4.1, -1.0, -4.1], [4.1, 8.0, -3.9]),
        Block([-4.1, -1.0, 3.9], [4.1, 8.0, 4.1]),
        Block([-4.1, 7.8, -4.1], [4.1, 8.0, 4.1]),
    ];
    let hotel = model_bytes_with_meshes(
        Some(&collision(&hotel_walls, &[])),
        roadway(&[[-3.9, -3.9, 3.9, 3.9, 0.1]]).as_ref(),
        [0.0; 3],
        false,
    );
    vec![
        ("config.cpp", PATCHES.as_bytes().to_vec()),
        ("houses/house_a.p3d", house),
        ("barn/barn_a.p3d", barn),
        ("shed/shed_a.p3d", shed),
        ("hotel/hotel_a.p3d", hotel),
    ]
}

/// The walls of a house of `long` by `wide` metres around its zero, with a gap of 1 m in the middle of the south wall,
/// and the corners of its roof.
fn walls_of(long: f32, wide: f32) -> Vec<Block> {
    let (x, z) = (long / 2.0, wide / 2.0);
    vec![
        wall(-x, -z, -x, z),
        wall(x, -z, x, z),
        wall(-x, -z, -0.6, -z),
        wall(0.6, -z, x, -z),
        wall(-x, z, x, z),
        roof(-x - 0.1, -z - 0.1, x + 0.1, z + 0.1),
    ]
}

/// The models of a second archive of the test install: a house of 11 m by 5.5 m, a barn of 9 m by 6.5 m and a shed of
/// 7.5 m by 4.5 m, each of them smaller than the model the first archive gives its building.
fn second_archive() -> Vec<(&'static str, Vec<u8>)> {
    let house = model_bytes_with_meshes(
        Some(&collision(
            &walls_of(11.0, 5.5),
            &[("doors1", door(0.0, -2.75, 0.1))],
        )),
        roadway(&[[-5.4, -2.65, 5.4, 2.65, 0.1]]).as_ref(),
        [0.0; 3],
        false,
    );
    let barn = model_bytes_with_meshes(
        Some(&collision(&walls_of(9.0, 6.5), &[])),
        roadway(&[[-4.4, -3.15, 4.4, 3.15, 0.1]]).as_ref(),
        [0.0; 3],
        false,
    );
    let shed = model_bytes_with_meshes(
        Some(&collision(
            &walls_of(7.5, 4.5),
            &[("doors1", door(0.0, -2.25, 0.1))],
        )),
        roadway(&[[-3.6, -2.15, 3.6, 2.15, 0.1]]).as_ref(),
        [0.0; 3],
        false,
    );
    vec![
        ("config.cpp", SECOND_PATCHES.as_bytes().to_vec()),
        ("residential/houses/house_b.p3d", house),
        ("residential/barn/barn_b.p3d", barn),
        ("residential/shed/shed_b.p3d", shed),
    ]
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
        // the archive is in the server install, where the catalogue reads the models, and in the client's, where the
        // game has the files, binarize takes them from and `patches_of` reads the `CfgPatches` of the world
        let client = self.env.steam.join("steamapps/common/DayZ");
        for (root, archive) in [(&self.env.server, ARCHIVE), (&client, CLIENT_ARCHIVE)] {
            pbo_pack::pack(root, archive, PREFIX, &house_archive());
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

    /// Puts a second archive of buildings into the install, in its server folder and in the client's: another model of
    /// each kind the farm has.
    fn with_a_second_archive(&self) {
        let client = self.env.steam.join("steamapps/common/DayZ");
        for (root, archive) in [
            (&self.env.server, SECOND_ARCHIVE),
            (&client, SECOND_CLIENT_ARCHIVE),
        ] {
            pbo_pack::pack(root, archive, SECOND_PREFIX, &second_archive());
        }
        // the loot of the other classes, and a farm for both houses: which of them the house takes is then a question
        // of their size alone
        let folder = self.env.server.join("mpmissions/dayzOffline.enoch");
        std::fs::write(
            folder.join("mapgroupproto.xml"),
            "<?xml version=\"1.0\"?><prototype>\
             <group name=\"Land_House_A\" lootmax=\"2\"><usage name=\"Farm\"/></group>\
             <group name=\"Land_Barn_A\" lootmax=\"2\"><usage name=\"Farm\"/></group>\
             <group name=\"Land_House_B\" lootmax=\"2\"><usage name=\"Farm\"/></group>\
             <group name=\"Land_Barn_B\" lootmax=\"2\"><usage name=\"Farm\"/></group>\
             <group name=\"Land_Shed_B\" lootmax=\"2\"><usage name=\"Farm\"/></group>\
             </prototype>",
        )
        .unwrap();
    }

    /// Writes an edit of the house of the test map to `edits/objects.toml`, pinned the way the build would have it.
    fn edit_house(&self, action: ObjectAction) {
        self.edit_building("building/way/20/0", HOUSE_MODEL, action);
    }

    /// Writes an edit of the building `id` to `edits/objects.toml`, pinned the way the build would have it.
    fn edit_building(&self, id: &str, model: &str, action: ObjectAction) {
        let id: ObjectId = id.parse().unwrap();
        let mut edits = ObjectEdits::load(&self.proj).unwrap();
        edits
            .set_object_edit(NewObjectEdit {
                object: id,
                generated_model: model.to_string(),
                generated_at: self.geo(HOUSE.0, HOUSE.1),
                generated_yaw_deg: 0.0,
                edit: action,
                by: By::User,
            })
            .unwrap();
        edits.save(&self.proj).unwrap();
    }

    /// Asks for the building `id` back (`[[wanted]]` of `edits/objects.toml`).
    fn set_wanted(&self, id: &str) {
        let mut edits = ObjectEdits::load(&self.proj).unwrap();
        edits.set_wanted(id.parse().unwrap(), By::User).unwrap();
        edits.save(&self.proj).unwrap();
    }

    /// Writes the terrain edits `new` to `edits/terrain.toml`.
    fn shapes(&self, new: Vec<NewShape>) {
        let mut edits = TerrainEdits::default();
        for shape in new {
            edits.add_shape(shape).unwrap();
        }
        edits.save(&self.proj).unwrap();
    }

    /// Puts the model `model` at `at` in map metres, as the user placed it.
    fn place_model(&self, model: &str, at: (f64, f64)) {
        let mut edits = ObjectEdits::load(&self.proj).unwrap();
        edits
            .add_model(NewModel {
                model: model.to_string(),
                at: self.geo(at.0, at.1),
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                roll_deg: 0.0,
                scale: 1.0,
                height: HeightMode::Ground,
                earthwork: None,
                by: By::User,
            })
            .unwrap();
        edits.save(&self.proj).unwrap();
    }

    /// The objects of the world file, as the build wrote them.
    fn world(&self) -> Vec<WorldObject> {
        EditableWorld::read(&mut &self.staged("test.wrp")[..])
            .unwrap()
            .objects
    }

    /// The plant archive of the install, which the vegetation stage plants from.
    fn with_plants(&self) {
        write_plants(&self.env.server);
    }

    /// The archives of the poles the power line stage places.
    fn with_poles(&self) {
        write_poles(&self.env.server);
    }

    /// [`Map::generate`] that ends when `stop` is asked.
    fn generate_stopped(
        &self,
        stages: Stages,
        stop: &Stop,
        progress: &dyn Fn(&str),
    ) -> Result<Generated, BuildError> {
        let p = Project::load(&self.proj).unwrap();
        generate_until(
            &self.proj,
            &p,
            &self.env.tools(),
            stages,
            None,
            stop,
            progress,
        )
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
fn the_report_counts_add_up() {
    let map = Map::new(ALL);
    map.with_buildings();
    map.build(stages(true));
    let report = map.report();
    let section = &report["buildings"];
    assert!(section.is_object(), "{section}");
    let count = |value: &serde_json::Value| value.as_u64().unwrap_or(0);
    let read = count(&section["read"]);
    let placed = count(&section["placed"]);
    let dropped = count(&section["dropped"]);
    assert!(read >= 3, "the farm has three buildings: {section}");
    assert!(placed > 0, "{section}");
    // read = placed + dropped, in total and for every kind of group
    assert_eq!(read, placed + dropped, "{section}");
    for kind in ["single", "farm", "village", "town"] {
        let groups = &section["groups"][kind];
        let of_kind = count(&groups["read"]);
        let there = count(&groups["placed"]);
        let reasons = groups["dropped"]
            .as_object()
            .unwrap_or_else(|| panic!("no dropped of {kind}: {groups}"));
        // every reason is listed, also those with 0
        assert_eq!(reasons.len(), 5, "{kind}: {groups}");
        let gone: u64 = reasons.values().map(count).sum();
        assert_eq!(of_kind, there + gone, "{kind}: {groups}");
    }
    // the buildings that stand have their models, their earth and their driveways
    assert!(
        !section["models"]
            .as_array()
            .unwrap_or(&Vec::new())
            .is_empty(),
        "{section}"
    );
    assert!(section["earth"]["pads"].is_number(), "{section}");
    assert!(section["moved"]["largest_m"].is_number(), "{section}");
    assert!(section["driveways"]["kept"].is_number(), "{section}");
    // the list the user copies an id from names every building that was left out
    for dropped in section["dropped_buildings"]
        .as_array()
        .unwrap_or(&Vec::new())
    {
        assert!(dropped["reason"].is_string(), "{dropped}");
        let id = dropped["id"].as_str().unwrap_or_default();
        assert!(
            id.starts_with("way/") || id.starts_with("relation/"),
            "{id}"
        );
    }
    // and the same map gives the same section again
    map.build(stages(true));
    assert_eq!(map.report()["buildings"], report["buildings"]);
}

#[test]
fn an_install_without_the_loot_prototype_builds_and_warns_once() {
    let map = Map::new(ALL);
    map.with_buildings();
    // the mission's `mapgroupproto.xml` is not there: no building has loot, and the build says so once
    let proto = map
        .env
        .server
        .join("mpmissions/dayzOffline.enoch/mapgroupproto.xml");
    assert!(proto.exists(), "the test map writes one");
    std::fs::remove_file(&proto).unwrap();
    map.build(stages(true));
    let warnings = map.generate(stages(true)).warnings;
    let told: Vec<&String> = warnings
        .iter()
        .filter(|line| line.contains("mapgroupproto.xml"))
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        has_a_house(&map.world_models()),
        "the farm stands all the same"
    );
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
    // the stage was on and had nothing to build: the section is there and all zeros
    let section = map.report()["buildings"].clone();
    assert!(section.is_object(), "{section}");
    assert_eq!(section["read"], 0);
    assert_eq!(section["placed"], 0);
    assert_eq!(section["dropped"], 0);
    assert_eq!(section["groups"]["farm"]["dropped"]["no_room"], 0);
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
    // every one stands on the flat ground
    for building in &stage.buildings {
        assert!(
            (building.zero_m - f64::from(FLAT_M)).abs() < 0.3,
            "{building:?}"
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
    // the shed's bounding centre is off the zero of its author: the world file has the position of that zero plus the
    // centre turned with it, the height of the zero, and the turn of the model
    let shed = stage
        .buildings
        .iter()
        .find(|building| building.model == SHED_PATH)
        .expect("the shed");
    let world = map.world();
    let transform = world
        .iter()
        .find(|object| object.model == SHED_PATH)
        .expect("the shed is in the world file")
        .transform;
    let (sin, cos) = shed.yaw.sin_cos();
    let [cx, cy, cz] = SHED_CENTRE.map(f64::from);
    let east = shed.at.0 + cx * cos + cz * sin;
    let north = shed.at.1 - cx * sin + cz * cos;
    for (got, want, what) in [
        (
            f64::from(transform[9]),
            east,
            "the east of the zero plus the centre",
        ),
        (f64::from(transform[11]), north, "the north of it"),
        (
            f64::from(transform[10]),
            shed.zero_m,
            "the height of the zero",
        ),
    ] {
        assert!(
            (got - want).abs() < 0.01,
            "{what}: {got} of {want}: {transform:?} {shed:?}"
        );
    }
    assert!(
        shed.yaw.cos().abs() < 0.95,
        "the shed stands turned: {:?}",
        shed.yaw
    );
    // the image of the model's x axis is the turned one, which is where its turn is read from
    let turn = f64::from(-transform[2]).atan2(f64::from(transform[0]));
    let off = (turn - shed.yaw + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    assert!(
        off.abs() < 1e-3,
        "the shed is turned {turn} of {}: {transform:?}",
        shed.yaw
    );
    assert_eq!(cy, 0.0);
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
    let changed = generated.changed_roads.as_deref().unwrap_or_default();
    let farm_road = changed
        .iter()
        .find(|changed| changed.road == "osm/way/11")
        .unwrap_or_else(|| panic!("{changed:?}"));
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

#[test]
fn a_town_builds_twice_the_same() {
    // a town of 62 buildings is the part of the stage with the most groups in a row: the same map built with one and with
    // eight threads must give the same world, the same config and the same report
    let map = Map::new(Opts { town: true, ..ALL });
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

/// The rectangle around the four corners of an outline of a building that stands.
fn rect_of(outline: &[(f64, f64)]) -> Option<Rect> {
    let (first, second, fourth) = (outline.first()?, outline.get(1)?, outline.get(3)?);
    let along = (second.0 - first.0, second.1 - first.1);
    let across = (fourth.0 - first.0, fourth.1 - first.1);
    let length = along.0.hypot(along.1);
    if length <= 0.0 {
        return None;
    }
    Some(Rect {
        centre: (
            first.0 + along.0.midpoint(across.0),
            first.1 + along.1.midpoint(across.1),
        ),
        along: (along.0 / length, along.1 / length),
        half: (length / 2.0, across.0.hypot(across.1) / 2.0),
    })
}

#[test]
fn every_placed_outline_is_free() {
    // no two buildings of the town stand one on the other, and none of the farm either
    let map = Map::new(Opts { town: true, ..ALL });
    map.with_buildings();
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    // 52 houses and 10 sheds, each on ground of its own: a town is more than 60 buildings
    assert!(
        stage
            .groups
            .iter()
            .any(|group| group.kind == GroupKind::Town),
        "no town: {:?}",
        stage.group_counts
    );
    assert!(
        stage.buildings.len() > 40,
        "only {} buildings stand: {:?}",
        stage.buildings.len(),
        stage.dropped
    );
    let rects: Vec<(BuildingId, Rect)> = stage
        .buildings
        .iter()
        .filter_map(|one| Some((one.id, rect_of(&one.outline)?)))
        .collect();
    let mut overlaps = Vec::new();
    for (i, (id, one)) in rects.iter().enumerate() {
        for (other, two) in rects.iter().skip(i + 1) {
            if push(one, two, 0.0).is_some() {
                overlaps.push((*id, *other));
            }
        }
    }
    assert!(
        overlaps.is_empty(),
        "buildings stand one on the other: {overlaps:?}"
    );
}

#[test]
fn a_house_added_far_off_changes_nothing_here() {
    // The test map is a kilometre square, so a house 2 km away cannot be had: this one stands at the far corner, 644 m
    // from the farm, more than ten times the 60 m a building may be moved. The ground rises, so that the buildings do
    // shape the terrain they stand on.
    let opts = Opts { slope: 0.15, ..ALL };
    let here = Map::new(opts);
    here.with_buildings();
    let there = Map::new(Opts {
        far_house: true,
        ..opts
    });
    there.with_buildings();
    let before = here.generate(stages(true));
    let after = there.generate(stages(true));
    let standing = |generated: &Generated| -> Vec<(String, (f64, f64), f64, f64)> {
        generated
            .buildings
            .as_ref()
            .expect("the stage ran")
            .buildings
            .iter()
            .map(|b| (b.model.clone(), b.at, b.yaw, b.zero_m))
            .collect()
    };
    let (one, two) = (standing(&before), standing(&after));
    // the map did change: the house of the far corner stands as a fourth building
    assert_eq!(one.len(), 3, "{one:?}");
    assert_eq!(two.len(), 4, "the far house stands: {two:?}");
    // every building of the farm keeps its model, its place, its turn and its height
    for farm in &one {
        assert!(two.contains(farm), "{farm:?} is not in {two:?}");
    }
    // and the terrain within 200 m of the farm is the one it was. It is checked that the buildings shaped that ground
    // at all, or the comparison would say nothing
    let nothing = here.generate(stages(false));
    let shaped_from = ground_within(&nothing.heightmap, HOUSE, 200.0);
    let here_m = ground_within(&before.heightmap, HOUSE, 200.0);
    assert!(
        shaped_from
            .iter()
            .zip(&here_m)
            .any(|(a, b)| (a - b).abs() > 1e-3),
        "the buildings shaped no ground: the comparison says nothing"
    );
    let there_m = ground_within(&after.heightmap, HOUSE, 200.0);
    assert_eq!(here_m, there_m, "the ground within 200 m of the farm");
}

/// The heights of `map` within `radius` metres of `at`, in the order of its vertices.
fn ground_within(map: &Heightmap, at: (f64, f64), radius: f64) -> Vec<f32> {
    let cell = f64::from(map.cell_m);
    let mut heights = Vec::new();
    for row in 0..map.size {
        for col in 0..map.size {
            let (x, y) = (f64::from(col) * cell, f64::from(row) * cell);
            if (x - at.0).abs() <= radius && (y - at.1).abs() <= radius {
                heights.push(map.at(col, row));
            }
        }
    }
    heights
}

#[test]
fn a_catalogue_model_missing_from_the_install_names_the_archive() {
    let map = Map::new(ALL);
    map.with_buildings();
    map.with_a_second_archive();
    // with both archives the house takes the model that fits its size and has loot, from the first one
    map.build(stages(true));
    let models = map.world_models();
    assert!(has_a_house(&models), "{models:?}");
    assert!(models.iter().any(|model| model == HOUSE_PATH), "{models:?}");
    assert!(!models.iter().any(|model| model == SECOND_HOUSE_PATH));
    // the archive of that model is gone from the game install, which is where the build reads the files of the models
    // from; the catalogue still knows the models, as it was read from the server install and kept
    let client = map
        .env
        .steam
        .join("steamapps/common/DayZ")
        .join(CLIENT_ARCHIVE);
    assert!(client.is_file(), "the test install writes it");
    std::fs::remove_file(&client).unwrap();
    // the build passes, names the archive once, and every building stands as a model of the other archive
    map.build(stages(true));
    let models = map.world_models();
    assert!(
        !models.iter().any(|model| model == HOUSE_PATH),
        "{models:?}"
    );
    for model in [SECOND_HOUSE_PATH, SECOND_BARN_PATH, SECOND_SHED_PATH] {
        assert!(
            models.iter().any(|one| one == model),
            "{model} of {models:?}"
        );
    }
    // the world requires the addon of the archive its buildings come from now, which the build writes in lower case
    let config = String::from_utf8(map.staged("config.cpp")).unwrap();
    assert!(
        config.to_lowercase().contains(&SECOND_ADDON.to_lowercase()),
        "{config}"
    );
    let warnings = map.generate(stages(true)).warnings;
    let named: Vec<&String> = warnings
        .iter()
        .filter(|line| line.contains("structures_residential.pbo"))
        .collect();
    assert_eq!(named.len(), 1, "{warnings:?}");
    assert!(
        named[0].contains("not in"),
        "the warning names the archive that is missing: {}",
        named[0]
    );
}

// ---- what the stages around the buildings need ---------------------------------------------------

/// The corners of the church in the forest of the test map: 40 m by 30 m around (560, 400).
fn church() -> [(f64, f64); 4] {
    [
        (540.0, 385.0),
        (580.0, 385.0),
        (580.0, 415.0),
        (540.0, 415.0),
    ]
}

/// The corners of the second church of the forest: 20 m by 15 m around (500, 470).
fn chapel() -> [(f64, f64); 4] {
    [
        (490.0, 462.5),
        (510.0, 462.5),
        (510.0, 477.5),
        (490.0, 477.5),
    ]
}

/// Whether `p` lies inside the ring `ring`.
fn inside(ring: &[(f64, f64)], (px, py): (f64, f64)) -> bool {
    let mut in_it = false;
    for (&(xa, ya), &(xb, yb)) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (ya > py) != (yb > py) && px < xa + (py - ya) / (yb - ya) * (xb - xa) {
            in_it = !in_it;
        }
    }
    in_it
}

/// How near `p` comes to the outline of the ring `ring`.
fn near(ring: &[(f64, f64)], p: (f64, f64)) -> f64 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(&a, &b)| segment_distance(p, a, b))
        .fold(f64::INFINITY, f64::min)
}

/// A square ring of half side `half` around the map point `(x, y)`, as `(lat, lon)`.
fn square(x: f64, y: f64, half: f64) -> Vec<(f64, f64)> {
    [(-half, -half), (half, -half), (half, half), (-half, half)]
        .iter()
        .map(|(dx, dy)| (lat_of(y + dy), lon_of(x + dx)))
        .collect()
}

/// A pad of the terrain edits, `offset` metres above the ground.
fn pad(ring: Vec<(f64, f64)>, offset: f64, stage: Stage) -> NewShape {
    NewShape {
        kind: ShapeKind::Pad,
        ring,
        line: Vec::new(),
        width_m: None,
        target: Some(Height::Offset(offset)),
        from: None,
        to: None,
        height_m: None,
        blend_m: 10.0,
        stage,
        attached: None,
        by: By::User,
    }
}

/// The archive `rel` of the fake server, with the prefix `prefix` and `files`: the path inside it and its bytes.
fn write_models(server: &Path, rel: &str, prefix: &str, files: &[(&str, Vec<u8>)]) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), prefix).unwrap();
    for (inside, bytes) in files {
        let file = tree.path().join(inside.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
    let mut warnings = Warnings::new();
    let packed =
        PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings).unwrap();
    let mut bytes = Vec::new();
    packed.write(&mut bytes).unwrap();
    let path = server.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A model whose bounding box is a tree's: 3 m to either side of its foot and 10 m above and below it.
fn plant_model() -> Vec<u8> {
    with_box(
        model_bytes(&[("x", [0.0; 3])]),
        [-3.0, -10.0, -3.0, 3.0, 10.0, 3.0],
    )
}

/// The model file `bytes` with the visual box `min`, `max` in its header, which the tree catalogue reads.
fn with_box(mut bytes: Vec<u8>, min_max: [f32; 6]) -> Vec<u8> {
    let lods = usize::try_from(u32::from_le_bytes(
        bytes.get(8..12).unwrap().try_into().unwrap(),
    ))
    .unwrap();
    let at = 12 + 4 * lods + 48;
    for (i, v) in min_max.iter().enumerate() {
        bytes
            .get_mut(at + 4 * i..at + 4 * i + 4)
            .unwrap()
            .copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

/// `addons/plants.pbo` of the fake server: a model for every tag of the shipped tag file that lies in it.
fn write_plants(server: &Path) {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let files: Vec<(&str, Vec<u8>)> = tags
        .keys()
        .filter_map(|path| Some((path.strip_prefix(r"dz\plants\")?, plant_model())))
        .collect();
    write_models(server, "addons/plants.pbo", r"DZ\plants", &files);
}

/// The archive of the poles of the power line stage, and its prefix.
const POLE_ARCHIVE: &str = "addons/structures_industrial_bliss.pbo";
const POLE_PREFIX: &str = r"DZ\structures_bliss\industrial";
/// The pole models the stage uses for a `minor_line`, with their half bounding boxes (across, up, along).
const POLES: [(&str, [f64; 3]); 4] = [
    (
        r"dz\structures_bliss\industrial\power\power_pole_wood5.p3d",
        [1.505, 4.608, 0.197],
    ),
    (
        r"dz\structures_bliss\industrial\power\power_pole_wood5_end.p3d",
        [1.505, 4.608, 0.634],
    ),
    (
        r"dz\structures_bliss\industrial\power\power_pole_wood5_j.p3d",
        [1.506, 4.608, 1.226],
    ),
    (
        r"dz\structures_bliss\industrial\power\power_pole_wood4_a.p3d",
        [1.520, 5.462, 0.203],
    ),
];

/// A model with the half bounding box `half`, and the bounding centre the game gives a pole.
fn pole_model([x, y, z]: [f64; 3]) -> Vec<u8> {
    #[expect(clippy::cast_possible_truncation, reason = "small test sizes")]
    let half = [-x, -y, -z, x, y, z].map(|v| v as f32);
    let mut bytes = with_box(model_bytes(&[("x", [0.0; 3])]), half);
    let lods = usize::try_from(u32::from_le_bytes(
        bytes.get(8..12).unwrap().try_into().unwrap(),
    ))
    .unwrap();
    // the centre follows the two boxes
    let centre = 12 + 4 * lods + 48 + 48;
    for (i, v) in SYNTHETIC_CENTRE.iter().enumerate() {
        bytes
            .get_mut(centre + 4 * i..centre + 4 * i + 4)
            .unwrap()
            .copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

/// The pole archive of the fake server, with the wire pieces the line hangs between them.
fn write_poles(server: &Path) {
    let mut files: Vec<(String, Vec<u8>)> = POLES
        .iter()
        .map(|(path, half)| {
            let name = path.rsplit('\\').next().unwrap_or(path);
            (format!("Power/{name}"), pole_model(*half))
        })
        .collect();
    for wire in [WIRE, WIRE_MAIN] {
        let name = wire.rsplit('\\').next().unwrap_or(wire);
        files.push((format!("Power/{name}"), pole_model([0.05, 0.4, 25.0])));
    }
    let files: Vec<(&str, Vec<u8>)> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    write_models(server, POLE_ARCHIVE, POLE_PREFIX, &files);
}

/// The road part the user places on the map by hand, which the build fits the ground to.
const ROAD_PART: &str = r"dz\structures\roads\parts\asf1_12.p3d";

// ---- the tests -----------------------------------------------------------------------------------

#[test]
fn the_changes_find_their_stretches() {
    // the lane of the farm is gravel in the pieces the build places, with the small streets on and off and with and
    // without a railway: the plan's changes and the small streets' meet in one graph
    for small_streets in [true, false] {
        for rail in [false, true] {
            let map = Map::new(Opts { rail, ..ALL });
            map.with_buildings();
            let generated = map.generate(Stages {
                small_streets,
                ..stages(true)
            });
            let lane: Vec<_> = generated
                .pieces
                .iter()
                .filter(|piece| {
                    // the lane runs from the road at 100 m to the farm at 340 m, at about 500 m east
                    piece.start.0 > 470.0
                        && piece.start.0 < 510.0
                        && piece.end.0 > 470.0
                        && piece.end.0 < 510.0
                        && piece.start.1 > 120.0
                        && piece.start.1 < 330.0
                        && piece.end.1 > 120.0
                        && piece.end.1 < 330.0
                })
                .collect();
            assert!(
                !lane.is_empty(),
                "small streets {small_streets}, rail {rail}: no piece of the lane in {:?}",
                generated
                    .pieces
                    .iter()
                    .map(|piece| (piece.start, piece.end, piece.family))
                    .collect::<Vec<_>>()
            );
            for piece in lane {
                assert_eq!(
                    piece.family,
                    Family::Grav,
                    "small streets {small_streets}, rail {rail}: {piece:?}"
                );
            }
        }
    }
}

#[test]
fn the_addon_of_a_house_is_required() {
    // no mod of the project holds the houses: the archive is the install's own, and the class the world needs is the
    // one its `config.cpp` declares. `patches_of` reads that config from the client install, where the game has its
    // files, so an archive of the server install alone would be named nowhere.
    let map = Map::new(ALL);
    map.with_buildings();
    map.build(stages(true));
    let config = String::from_utf8(map.staged("config.cpp")).unwrap();
    let required = config
        .split_once("requiredAddons[] = {")
        .map(|(_, rest)| rest.split('}').next().unwrap_or_default())
        .unwrap_or_default();
    // the build writes the class names of an archive in lower case (see `required_addons_include_the_used_mods_patches`)
    assert!(
        required.to_lowercase().contains(&ADDON.to_lowercase()),
        "{config}"
    );
}

#[test]
fn a_removed_driveway_is_not_painted() {
    let map = Map::new(ALL);
    map.with_buildings();
    let off = map.generate(stages(false));
    let on = map.generate(stages(true));
    let line = |generated: &Generated, way: i64| -> Vec<(f64, f64)> {
        generated
            .features
            .iter()
            .find(|feature| feature.way_id == way)
            .map(|feature| feature.points.clone())
            .unwrap_or_default()
    };
    // the driveway that serves no building is painted with the stage off ...
    let unused = line(&off, 41);
    assert_eq!(unused.len(), 2, "{unused:?}");
    for at in &unused {
        assert_eq!(
            off.surfaces.at(at.0, at.1),
            SurfaceClass::Soil,
            "the driveway is painted at {at:?}"
        );
    }
    // ... and with the stage on it is gone, and its ground is not painted
    assert!(
        line(&on, 41).is_empty(),
        "the driveway that serves nothing goes"
    );
    for at in &unused {
        assert_ne!(
            on.surfaces.at(at.0, at.1),
            SurfaceClass::Soil,
            "the removed driveway is painted at {at:?}"
        );
    }
    // the driveway of the farm serves the house, and it stays painted
    let kept = line(&on, 40);
    assert!(!kept.is_empty(), "the driveway of the farm is there");
    for at in &kept {
        assert_eq!(
            on.surfaces.at(at.0, at.1),
            SurfaceClass::Soil,
            "the kept driveway is painted at {at:?}"
        );
    }
}

#[test]
fn no_tree_in_a_house_and_a_tree_where_a_dropped_one_was() {
    let map = Map::new(Opts {
        forest: true,
        ..ALL
    });
    map.with_buildings();
    map.with_plants();
    let generated = map.generate(Stages {
        vegetation: true,
        ..stages(true)
    });
    let stage = generated.buildings.as_ref().expect("the stage ran");
    assert!(
        !generated.vegetation.is_empty(),
        "the forest is planted: {:?}",
        generated.vegetation_report
    );
    // no plant stands in a building the build placed
    for building in &stage.buildings {
        for plant in &generated.vegetation {
            assert!(
                !inside(&building.outline, (plant.x, plant.y)),
                "{} stands in {}",
                plant.model,
                building.model
            );
        }
    }
    assert!(
        !generated
            .violations
            .iter()
            .any(|violation| violation.rule == Rule::TreeInBuilding),
        "{:?}",
        generated.violations
    );
    // the church is no building: nothing keeps its ground free, and the trees stand in it
    assert!(
        !stage
            .buildings
            .iter()
            .any(|building| building.id == BuildingId::Way(62)),
        "{:?}",
        stage.buildings
    );
    let church: Vec<(f64, f64)> = church().to_vec();
    assert!(
        generated
            .vegetation
            .iter()
            .any(|plant| inside(&church, (plant.x, plant.y))),
        "a tree where the church was"
    );
}

#[test]
fn the_driveway_of_the_farm_ends_at_the_wall_of_the_house() {
    let map = Map::new(ALL);
    map.with_buildings();
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let house = stage
        .buildings
        .iter()
        .find(|building| building.model == HOUSE_PATH)
        .unwrap_or_else(|| panic!("the house stands: {:?}", stage.buildings));
    let driveway: Vec<(f64, f64)> = generated
        .features
        .iter()
        .find(|feature| feature.way_id == 40)
        .map(|feature| feature.points.clone())
        .unwrap_or_default();
    assert!(driveway.len() >= 2, "{driveway:?}");
    // OpenStreetMap draws it into the middle of the house, and the lane is at its other end
    assert!(
        inside(&house.outline, DRIVEWAY_END),
        "the driveway reaches into the house: {:?}",
        house.outline
    );
    // what the build keeps ends at the wall: no part of it runs inside the house, and none of it is painted there
    for pair in driveway.windows(2) {
        let &[a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let mut walked = 0.0;
        while walked < length {
            let share = walked / length;
            let at = (a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share);
            assert!(
                !inside(&house.outline, at),
                "the driveway runs inside the house at {at:?}: {driveway:?}"
            );
            walked += 1.0;
        }
    }
    assert!(
        driveway
            .last()
            .is_some_and(|end| !inside(&house.outline, *end)),
        "the driveway ends at the wall: {driveway:?}"
    );
    // the place in the middle of the house that the driveway used to paint is no path any more
    assert_ne!(
        generated.surfaces.at(DRIVEWAY_END.0, DRIVEWAY_END.1),
        SurfaceClass::Soil,
        "the ground inside the house is no path"
    );
}

#[test]
fn no_plant_stands_in_front_of_a_door() {
    let map = Map::new(Opts {
        forest: true,
        ..ALL
    });
    map.with_buildings();
    map.with_plants();
    let generated = map.generate(Stages {
        vegetation: true,
        ..stages(true)
    });
    let stage = generated.buildings.as_ref().expect("the stage ran");
    assert!(
        !generated.vegetation.is_empty(),
        "the forest is planted: {:?}",
        generated.vegetation_report
    );
    // the ground in front of a door keeps the plants out, as the outline of the building does
    let mut fronts = 0;
    for building in &stage.buildings {
        for front in &building.fronts {
            fronts += 1;
            for plant in &generated.vegetation {
                assert!(
                    !front.contains((plant.x, plant.y)),
                    "{} stands in front of a door of {} at {:?}",
                    plant.model,
                    building.model,
                    (plant.x, plant.y)
                );
            }
        }
    }
    assert!(fronts > 0, "the house of the farm has a door: {stage:?}");
}

#[test]
fn no_pole_in_a_house() {
    let map = Map::new(Opts { line: true, ..ALL });
    map.with_buildings();
    map.with_poles();
    let generated = map.generate(Stages {
        power: true,
        ..stages(true)
    });
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let poles: Vec<&PlacedObject> = generated
        .objects
        .iter()
        .filter(|object| object.id.as_ref().is_some_and(|id| id.preset == "power"))
        .collect();
    assert!(
        !poles.is_empty(),
        "the line is built: {:?}",
        generated.power_report
    );
    // the site of the bend is inside the house of the farm, so a pole stands there unless the stage keeps the
    // building's own ground free: it is the rings of the buildings that move it, and the test goes red with them gone
    let house = &stage.buildings[0];
    assert!(
        inside(&house.outline, LINE_TURN),
        "the bend is inside the house: {:?}",
        house.outline
    );
    for pole in &poles {
        let at = (pole.x, pole.y);
        for building in &stage.buildings {
            assert!(
                !inside(&building.outline, at),
                "a pole at {at:?} stands in {}",
                building.model
            );
        }
    }
}

#[test]
fn a_wire_over_a_roof_keeps_a_metre_above_it_or_the_span_is_reported() {
    let map = Map::new(Opts {
        line: true,
        tower: true,
        ..ALL
    });
    map.with_buildings();
    map.with_poles();
    let generated = map.generate(Stages {
        power: true,
        ..stages(true)
    });
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let hotel = stage
        .buildings
        .iter()
        .find(|building| building.model == TOWER_PATH)
        .unwrap_or_else(|| panic!("the hotel stands: {:?}", stage.buildings));
    // the line of the poles passes over its roof
    assert!(hotel.height_m > 7.0, "{hotel:?}");
    let report = generated.power_report.as_ref().expect("the line is built");
    // no wire can keep a metre above this roof: the span over it keeps none, and the build says so
    let without = generated
        .violations
        .iter()
        .filter(|violation| violation.rule == Rule::PowerSpanWithoutWires)
        .count();
    let over_a_roof = generated
        .violations
        .iter()
        .filter(|violation| {
            violation.rule == Rule::PowerWireLow && violation.message.contains("a roof")
        })
        .count();
    assert!(
        without + over_a_roof > 0,
        "no span is reported over the roof of the hotel: {report:?} {:?}",
        generated.violations
    );
    // a wire that is too low over the hotel names the roof, not the ground
    for violation in generated
        .violations
        .iter()
        .filter(|violation| violation.rule == Rule::PowerWireLow)
    {
        if inside(&hotel.outline, violation.at) {
            assert!(
                violation.message.contains("a roof"),
                "{}",
                violation.message
            );
        }
    }
}

#[test]
fn a_house_the_user_placed_by_hand_keeps_its_rectangle() {
    let map = Map::new(ALL);
    map.with_buildings();
    // the user put the house of the catalogue down beside the farm: its zero is off the house of OpenStreetMap, its
    // rectangle reaches into it, and the square of its zero with the metre a building keeps does not
    let by_hand = (480.5, 385.5);
    map.place_model(HOUSE_MODEL, by_hand);
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let (half_x, half_y) = (5.1, 3.1);
    let rect = [
        (by_hand.0 - half_x, by_hand.1 - half_y),
        (by_hand.0 + half_x, by_hand.1 - half_y),
        (by_hand.0 + half_x, by_hand.1 + half_y),
        (by_hand.0 - half_x, by_hand.1 + half_y),
    ];
    for building in &stage.buildings {
        let overlap = rect.iter().any(|corner| inside(&building.outline, *corner))
            || building.outline.iter().any(|corner| inside(&rect, *corner));
        assert!(
            !overlap,
            "{} stands in the rectangle of the model the user placed: {:?} of {rect:?}",
            building.model, building.outline
        );
    }
    // the house of the farm makes room for it, or goes
    if let Some(house) = stage
        .buildings
        .iter()
        .find(|building| building.id == BuildingId::Way(20))
    {
        assert!(
            house.moved_m > 0.3,
            "the house did not make room for the model: {house:?}"
        );
    }
}

#[test]
fn no_road_vertex_and_no_shaped_vertex_moves() {
    // a map that rises towards the east, a pad of the ground stage, a pad of the finish stage around the house and the
    // barn, and a road part the user placed, whose fit pad is the build's own earthwork
    let map = Map::new(Opts { slope: 0.02, ..ALL });
    map.with_buildings();
    map.shapes(vec![
        pad(square(300.0, 380.0, 40.0), 5.0, Stage::Ground),
        pad(square(480.0, 380.0, 12.0), 2.0, Stage::Finish),
    ]);
    map.place_model(ROAD_PART, (700.0, 300.0));
    let off = map.generate(stages(false));
    let on = map.generate(stages(true));
    assert!(on.buildings.is_some(), "the stage ran");
    let height = |generated: &Generated, at: (f64, f64)| {
        f64::from(generated.heightmap.sample(at.0, at.1).height)
    };
    let mut points: Vec<(f64, f64)> = Vec::new();
    // every vertex of a road or a path
    points.extend(off.features.iter().flat_map(|f| f.points.iter().copied()));
    // every vertex the user shaped, and the ones under the fit pad of the placed road part
    points.extend([
        (300.0, 380.0),
        (260.0, 380.0),
        (340.0, 380.0),
        (300.0, 340.0),
        (300.0, 420.0),
    ]);
    points.extend([
        (480.0, 380.0),
        (468.0, 380.0),
        (492.0, 380.0),
        (480.0, 368.0),
        (480.0, 392.0),
    ]);
    points.extend([
        (700.0, 300.0),
        (694.0, 300.0),
        (706.0, 300.0),
        (700.0, 306.0),
        (700.0, 294.0),
    ]);
    // and under every object the build made before the buildings
    points.extend(off.objects.iter().map(|object| (object.x, object.y)));
    for at in points {
        let a = height(&off, at);
        let b = height(&on, at);
        assert!(
            (a - b).abs() < 1e-3,
            "the ground at {at:?} moved: {a} -> {b}"
        );
    }
    // and the buildings did shape the ground that is theirs: a shed may stand no more than 8 cm above the ground, and
    // this map rises more than that across it
    assert!(
        on.heightmap
            .h
            .iter()
            .zip(&off.heightmap.h)
            .any(|(a, b)| (a - b).abs() > 1e-3),
        "the buildings shaped no vertex at all"
    );
    let stage = on.buildings.as_ref().expect("the stage ran");
    let shed = stage
        .buildings
        .iter()
        .find(|building| building.model == SHED_PATH)
        .expect("the shed");
    assert!(
        (height(&on, shed.at) - shed.zero_m).abs() < 0.3,
        "{:?}",
        shed.zero_m
    );
}

#[test]
fn a_moved_house_gets_its_ground_and_its_neighbour_makes_room() {
    // a slope steep enough that the ground under the house is outside the bounds without its earth
    let map = Map::new(Opts { slope: 0.15, ..ALL });
    map.with_buildings();
    // the user moves the house onto the barn's place
    let at = (500.0, 380.0);
    map.edit_house(ObjectAction::Moved {
        at: map.geo(at.0, at.1),
        yaw_deg: 90.0,
    });
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let house = stage
        .buildings
        .iter()
        .find(|building| building.id == BuildingId::Way(20))
        .expect("the house stands where the user wants it");
    assert!(house.by_user, "{house:?}");
    assert!(house.moved_m < 1.0, "{house:?}");
    let (sin, cos) = house.yaw.sin_cos();
    assert!(sin.abs() > 0.99 && cos.abs() < 0.01, "{house:?}");
    // its ground is its own: the ground under the rectangle keeps the house's room and its foundation reaches the
    // ground, where the bare slope would stand over the zero and cut the house in two
    let height = |at: (f64, f64)| f64::from(generated.heightmap.sample(at.0, at.1).height);
    let (cx, cy) = house.at;
    let mut under: Vec<(f64, (f64, f64))> = house
        .outline
        .iter()
        .map(|corner| (height(*corner) - house.zero_m, *corner))
        .collect();
    for dx in [-3.0, 0.0, 3.0] {
        for dy in [-2.0, 0.0, 2.0] {
            let at = (cx + dx, cy + dy);
            under.push((height(at) - house.zero_m, at));
        }
    }
    for (over, at) in &under {
        assert!(
            *over <= 0.0,
            "the ground at {at:?} stands {over} over the zero of the house"
        );
        assert!(
            *over > -0.75,
            "the ground at {at:?} falls {over} under the zero of the house, under its foundation"
        );
    }
    // the barn makes room: it stands no longer, or somewhere else
    match stage
        .buildings
        .iter()
        .find(|building| building.id == BuildingId::Way(21))
    {
        None => assert!(
            stage
                .dropped
                .iter()
                .any(|(id, _)| *id == BuildingId::Way(21)),
            "{:?}",
            stage.dropped
        ),
        Some(barn) => assert!(
            barn.moved_m > 5.0 && near(&house.outline, barn.at) > 1.0,
            "{barn:?}"
        ),
    }
    // and the report tells of the buildings of the map, the house among them
    let section = generated
        .building_report
        .as_ref()
        .expect("the section of the buildings is there");
    assert!(section.placed > 0, "{section:?}");
    assert_eq!(
        section.read,
        section.placed + section.dropped,
        "{section:?}"
    );
    assert!(
        section
            .models
            .iter()
            .any(|model| model.path.contains("house_")),
        "{:?}",
        section.models
    );
    assert!(section.earth.pads > 0, "{section:?}");
}

#[test]
fn a_house_with_a_gone_model_is_chosen_anew() {
    let map = Map::new(ALL);
    map.with_buildings();
    let gone = r"dz\structures\residential\gone\gone.p3d";
    map.edit_house(ObjectAction::Replaced {
        model: gone.to_string(),
    });
    let generated = map.generate(stages(true));
    // a finding of the build, and no warning beside it: nothing is said twice
    assert!(
        generated.violations.iter().any(|violation| {
            violation.rule == Rule::BuildingModelMissing && violation.message.contains("way/20")
        }),
        "{:?}",
        generated.violations
    );
    assert!(
        !generated
            .warnings
            .iter()
            .any(|line| line.contains("chosen anew")),
        "{:?}",
        generated.warnings
    );
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let house = stage
        .buildings
        .iter()
        .find(|building| building.id == BuildingId::Way(20))
        .expect("the house stands");
    assert_eq!(house.model, HOUSE_PATH);
}

#[test]
fn an_orphan_stands_as_an_object() {
    let map = Map::new(ALL);
    map.with_buildings();
    // the user moves a building that OpenStreetMap has no more: it stands as an object of its own
    let at = (560.0, 380.0);
    map.edit_building(
        "building/way/99/0",
        HOUSE_MODEL,
        ObjectAction::Moved {
            at: map.geo(at.0, at.1),
            yaw_deg: 0.0,
        },
    );
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    assert!(
        !stage
            .buildings
            .iter()
            .any(|building| building.id == BuildingId::Way(99)),
        "no building stands there: {:?}",
        stage.buildings
    );
    let position = generated
        .objects
        .iter()
        .position(|object| {
            object.model == HOUSE_MODEL
                && (object.x - at.0).abs() < 1.0
                && (object.y - at.1).abs() < 1.0
        })
        .unwrap_or_else(|| panic!("the orphan is no object: {:?}", generated.objects));
    let zero = f64::from(generated.heights[position]);
    let ground = f64::from(generated.heightmap.sample(at.0, at.1).height);
    assert!((zero - ground).abs() < 0.5, "{zero} {ground}");
    // and it is in the world file
    map.build(stages(true));
    assert!(
        map.world().iter().any(|object| object.model == HOUSE_MODEL
            && (f64::from(object.transform[9]) - at.0).abs() < 2.0),
        "{:?}",
        map.world_models()
    );
}

#[test]
fn a_wish_without_openstreetmap_is_told() {
    // the map has no OpenStreetMap data at all, and the user wants a building back
    let map = Map::new(Opts { osm: false, ..ALL });
    map.set_wanted("building/way/20/0");
    let generated = map.generate(stages(true));
    assert!(generated.buildings.is_none());
    assert!(
        generated
            .warnings
            .iter()
            .any(|line| line.contains("no OpenStreetMap data")),
        "{:?}",
        generated.warnings
    );
    // the wish stays in its file
    assert!(
        std::fs::read_to_string(map.proj.join("edits/objects.toml"))
            .unwrap()
            .contains("way/20")
    );
}

#[test]
fn what_is_not_placed_comes_with_its_name_kind_place_and_reason() {
    // the two churches of the forest have no model in the install, the one the user wants back is still dropped, and
    // the house the user takes away is no entry of the list at all
    let map = Map::new(Opts {
        forest: true,
        ..ALL
    });
    map.with_buildings();
    map.edit_house(ObjectAction::Deleted);
    map.set_wanted("building/way/65/0");
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    let not_placed = &stage.not_placed;
    // what the user took away is no entry: Reset brings it back. It is still in `dropped`
    assert!(
        !not_placed.iter().any(|one| one.id == BuildingId::Way(20)),
        "{not_placed:?}"
    );
    assert!(
        stage
            .dropped
            .iter()
            .any(|(id, reason)| *id == BuildingId::Way(20) && *reason == DropReason::UserDeleted),
        "`dropped` keeps every reason: {:?}",
        stage.dropped
    );
    // the church in the forest: named, a church, where it is, and no model of its kind
    let church = not_placed
        .iter()
        .find(|one| one.id == BuildingId::Way(62))
        .expect("the church is not placed");
    assert_eq!(church.reason, DropReason::NoModel);
    assert_eq!(church.name.as_deref(), Some("St. Nepomuk"));
    assert_eq!(church.kind, "church");
    assert!(
        (church.at.0 - 560.0).abs() < 3.0 && (church.at.1 - 400.0).abs() < 3.0,
        "the middle of it, as the projection of the map has it: {:?}",
        church.at
    );
    assert!(!church.wanted, "nobody asked for this one");
    // the second church is told by its address, and it is the one that is wanted back
    let second = not_placed
        .iter()
        .find(|one| one.id == BuildingId::Way(65))
        .expect("the second church is not placed");
    assert_eq!(second.name.as_deref(), Some("Kirchgasse 7"));
    assert_eq!(second.reason, DropReason::NoModel);
    assert!(
        second.wanted,
        "the wish was there before the build, and it was dropped all the same"
    );
    // named ones first, by name: "Kirchgasse 7" before "St. Nepomuk"
    let names: Vec<Option<&str>> = not_placed.iter().map(|one| one.name.as_deref()).collect();
    assert_eq!(names, vec![Some("Kirchgasse 7"), Some("St. Nepomuk")]);
}

#[test]
fn every_wish_of_the_file_is_in_the_generation_it_read() {
    // a wish for a building OpenStreetMap no longer has, and one for a building that also has an edit: the generation
    // read both, whatever it made of them, so that the editor can say that nothing waits for them
    let map = Map::new(Opts {
        forest: true,
        ..ALL
    });
    map.with_buildings();
    map.edit_house(ObjectAction::Deleted);
    map.set_wanted("building/way/20/0");
    map.set_wanted("building/way/9999/0");
    let generated = map.generate(stages(true));
    let stage = generated.buildings.as_ref().expect("the stage ran");
    assert_eq!(
        stage.wanted,
        vec![BuildingId::Way(20), BuildingId::Way(9999)],
        "every wish of the file, sorted"
    );
}

#[test]
fn a_stop_ends_the_stage() {
    for line in ["Reading the building models", "Placing the buildings"] {
        let map = Map::new(ALL);
        map.with_buildings();
        let stop = Stop::new();
        let seen = std::cell::RefCell::new(Vec::new());
        let progress = |what: &str| {
            seen.borrow_mut().push(what.to_string());
            if what == line {
                stop.ask();
            }
        };
        let outcome = map.generate_stopped(stages(true), &stop, &progress);
        assert!(
            matches!(outcome, Err(BuildError::Stopped(_))),
            "{line}: {:?}",
            outcome.err()
        );
        // the stop is asked inside the building stage, so no stage after it may start: its own lines would be here
        let seen = seen.into_inner();
        assert_eq!(
            seen.last().map(String::as_str),
            Some(line),
            "{line}: the build went on after the stop: {seen:?}"
        );
    }
}
