// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forest object stage in the build: hunting stands, feeding places, wood piles, beetle traps and anthills on a
//! synthetic map, with the game's models faked, and with the stage off the world as it is without it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod kept;
mod laid_water;
mod osm_map;
mod pbo_pack;
mod plants_fake;
mod rocks_fake;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use laid_water::laid_water;
use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::forestry::models::{FOREST_MODELS, ForestModel, ObjectKind, forest_model};
use naves_core::forestry::space::kept_free;
use naves_core::forestry::{FOREST_PRESET, ForestObject};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{ObjectId, PlacedObject, Tilt};
use naves_core::project::{FillForm, FillSetting, ForestObjectSettings, Project, TreeCoverFile};
use naves_core::seat::Seat;
use naves_core::stop::Stop;
use naves_core::surround::{KeepKind, Outline};
use naves_core::validate::Rule;
use naves_core::vegetation::tags::{Kind, SHIPPED_TAGS, read_tags};
use naves_core::water::pieces::PLANE_ORIGIN_BELOW_SURFACE_M;
use naves_export::build::{BuildError, build_until, build_with, has_own_origin};
use naves_export::catalog_read::check_forest_models;
use naves_export::game_files::GameFiles;
use naves_export::generate::{Generated, Stages, generate_until, generate_with};
use naves_export::plant_library::LIBRARY;
use naves_export::testing::FakeEnv;
use naves_export::vegetation_stage::plant_transform;
use naves_formats::odol::synthetic::boxed_model_bytes;
use naves_formats::wrp8::{EditableWorld, WorldObject};
use osm_map::{CENTRE, FLAT_M, MAP_M, dem, lat_of, lon_of, pbf};
use plants_fake::write_plants;
use rocks_fake::write_rock_models;

/// The bounding centre of every model of the fake archives.
const CENTRE_OF: [f32; 3] = [0.3, 1.5, -0.2];
/// A model that is not of the table, with [`CENTRE_OF`] as its centre.
const ROCK: &str = "dz\\rocks\\rock_big.p3d";

#[derive(Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "switches of a test map")]
struct Opts {
    /// The OpenStreetMap data at all.
    osm: bool,
    /// A forest over most of the map.
    forest: bool,
    /// Its `leaf_type`.
    leaf: &'static str,
    /// The mapped stand and feeding place.
    mapped: bool,
    /// Rise per metre towards the east.
    slope: f64,
    /// A building over the place of the mapped stand and all around it.
    built_over: bool,
}

const ALL: Opts = Opts {
    osm: true,
    forest: true,
    leaf: "needleleaved",
    mapped: true,
    slope: 0.08,
    built_over: false,
};

/// The nodes of the mapped stand and of the mapped feeding place (areas, of which the centroid counts).
const STAND_WAY: i64 = 70;

fn project(proj: &Path, opts: Opts) {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/flat.tif"), dem(opts.slope, FLAT_M)).unwrap();
    let mut nodes = Vec::new();
    let mut ways = Vec::new();
    let mut id = 100;
    let mut area = |way: i64,
                    (x0, y0, x1, y1): (f64, f64, f64, f64),
                    tags: Vec<(&'static str, &'static str)>,
                    nodes: &mut Vec<(i64, f64, f64)>| {
        let refs: Vec<i64> = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .iter()
            .map(|&(x, y)| {
                id += 1;
                nodes.push((id, lat_of(y), lon_of(x)));
                id
            })
            .collect();
        let mut ring = refs.clone();
        ring.extend(refs.first().copied());
        (way, ring, tags)
    };
    if opts.forest {
        // two woods with open ground between them and around them: forest lines for the stands
        let tags = vec![("landuse", "forest"), ("leaf_type", opts.leaf)];
        ways.push(area(
            60,
            (80.0, 80.0, 920.0, 440.0),
            tags.clone(),
            &mut nodes,
        ));
        ways.push(area(61, (80.0, 560.0, 920.0, 920.0), tags, &mut nodes));
    }
    if opts.mapped {
        ways.push(area(
            STAND_WAY,
            (298.0, 248.0, 302.0, 252.0),
            vec![("amenity", "hunting_stand")],
            &mut nodes,
        ));
        ways.push(area(
            71,
            (598.0, 248.0, 602.0, 252.0),
            vec![("amenity", "game_feeding")],
            &mut nodes,
        ));
    }
    if opts.built_over {
        ways.push(area(
            72,
            (270.0, 220.0, 330.0, 280.0),
            vec![("building", "yes")],
            &mut nodes,
        ));
    }
    // a track through each wood
    for (way, y) in [(10, 300.0), (11, 700.0)] {
        id += 2;
        nodes.push((id - 1, lat_of(y), lon_of(20.0)));
        nodes.push((id, lat_of(y), lon_of(980.0)));
        ways.push((
            way,
            vec![id - 1, id],
            vec![("highway", "track"), ("surface", "gravel")],
        ));
    }
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/flat.tif".into()];
    // enough of every kind on 0.6 km² of forest
    let f = &mut p.forest_objects;
    (f.hunting_stand, f.feed_shack, f.feed_rack) = (8.0, 6.0, 8.0);
    (f.wood_piles, f.beetle_trap, f.anthill) = (8.0, 8.0, 20.0);
    if opts.osm {
        std::fs::write(proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
        p.sources.osm = vec!["osm/map.osm.pbf".into()];
    }
    p.save(proj).unwrap();
    if opts.osm {
        naves_export::osm_import::import(proj, &p, false).unwrap();
    }
}

/// The model of the table as the game would have it, `grow` metres wider.
fn model_bytes_of(model: &ForestModel, grow: f64) -> Vec<u8> {
    let local = |p: [f64; 3], extra: f64| {
        #[expect(clippy::cast_possible_truncation, reason = "small test sizes")]
        let v = [
            (p[0] + extra) as f32 - CENTRE_OF[0],
            p[1] as f32 - CENTRE_OF[1],
            p[2] as f32 - CENTRE_OF[2],
        ];
        v
    };
    boxed_model_bytes(
        local(model.shape.min, 0.0),
        local(model.shape.max, grow),
        CENTRE_OF,
    )
}

/// The addon and folder of each archive that holds models of the table.
const ARCHIVES: [(&str, &str, &str); 3] = [
    (
        "structures_residential",
        "DZ\\structures\\residential",
        "DZ_Structures_Residential",
    ),
    (
        "structures_industrial",
        "DZ\\structures\\industrial",
        "DZ_Structures_Industrial",
    ),
    (
        "structures_specific_bliss",
        "DZ\\structures_bliss\\specific",
        "DZ_Structures_Bliss_Specific",
    ),
];

/// Writes the archives of the forest models into `root/Addons` (or `addons` for the server); `grow` widens every
/// model of the kind.
fn write_models(env: &FakeEnv, grow: Option<(ObjectKind, f64)>) {
    let client = env.steam.join("steamapps/common/DayZ");
    for (pbo, prefix, addon) in ARCHIVES {
        let below = format!("{}\\", prefix.to_ascii_lowercase());
        let mut files: Vec<(String, Vec<u8>)> = FOREST_MODELS
            .iter()
            .filter_map(|m| {
                let inside = m.path.strip_prefix(&below)?;
                let extra = grow.filter(|(k, _)| *k == m.kind).map_or(0.0, |(_, g)| g);
                Some((inside.replace('\\', "/"), model_bytes_of(m, extra)))
            })
            .collect();
        files.push((
            "config.cpp".to_string(),
            format!("class CfgPatches {{ class {addon} {{ requiredAddons[] = {{}}; }}; }};\n")
                .into_bytes(),
        ));
        let files: Vec<(&str, Vec<u8>)> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        pbo_pack::pack(&client, &format!("Addons/{pbo}.pbo"), prefix, &files);
        // binarize's drive takes the industrial archive from the server
        if pbo == "structures_industrial" {
            pbo_pack::pack(&env.server, &format!("addons/{pbo}.pbo"), prefix, &files);
        }
    }
    pbo_pack::pack(
        &client,
        "Addons/rocks.pbo",
        "DZ\\rocks",
        &[(
            "rock_big.p3d",
            boxed_model_bytes([-1.0; 3], [1.0; 3], CENTRE_OF),
        )],
    );
}

struct Map {
    _dir: tempfile::TempDir,
    env: FakeEnv,
    proj: PathBuf,
}

impl Map {
    fn new(opts: Opts) -> Map {
        let dir = tempfile::tempdir().unwrap();
        let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        project(&proj, opts);
        write_models(&env, None);
        write_plants(&env.server);
        Map {
            _dir: dir,
            env,
            proj,
        }
    }

    fn load(&self) -> Project {
        Project::load(&self.proj).unwrap()
    }

    fn generate(&self, stages: Stages) -> Generated {
        generate_with(&self.proj, &self.load(), &self.env.tools(), stages, &|_| {}).unwrap()
    }

    fn build(&self, stages: Stages) -> PathBuf {
        build_with(&self.proj, &self.env.tools(), stages, &|_| {})
            .unwrap()
            .mission_dir
    }

    fn staged(&self, name: &str) -> Vec<u8> {
        std::fs::read(
            self.proj
                .join("build/staging/P/naves/worlds/test")
                .join(name),
        )
        .unwrap()
    }

    fn world(&self) -> Vec<WorldObject> {
        EditableWorld::read(&mut &self.staged("test.wrp")[..])
            .unwrap()
            .objects
    }

    fn config(&self) -> String {
        String::from_utf8(self.staged("config.cpp")).unwrap()
    }

    fn report(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.proj.join("build/report.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

/// The vegetation with the forest objects.
fn on() -> Stages {
    Stages {
        vegetation: true,
        forest_objects: true,
        ..Stages::NO_PLANTS
    }
}

/// The vegetation without them.
fn off() -> Stages {
    Stages {
        forest_objects: false,
        ..on()
    }
}

fn objects(generated: &Generated) -> Vec<(&PlacedObject, f32, Tilt)> {
    let f = &generated.forestry;
    assert_eq!(f.objects.len(), f.zeros_m.len());
    assert_eq!(f.objects.len(), f.tilts.len());
    f.objects
        .iter()
        .zip(&f.zeros_m)
        .zip(&f.tilts)
        .map(|((o, &z), &t)| (o, z, t))
        .collect()
}

fn model_of(object: &PlacedObject) -> &'static ForestModel {
    forest_model(&object.model).unwrap()
}

/// The object as the stage knows it, for what it keeps free.
fn as_forest_object(object: &PlacedObject) -> ForestObject {
    ForestObject {
        id: object.id.clone().unwrap(),
        model: model_of(object),
        at: (object.x, object.y),
        yaw: object.yaw,
        seat: Seat {
            zero_m: 0.0,
            buried_m: 0.0,
            tilt: Tilt::default(),
        },
    }
}

fn of_kind(generated: &Generated, kind: ObjectKind) -> Vec<PlacedObject> {
    objects(generated)
        .into_iter()
        .filter(|(o, ..)| forest_model(&o.model).is_some_and(|m| m.kind == kind))
        .map(|(o, ..)| o.clone())
        .collect()
}

fn mapped_stand_id() -> ObjectId {
    format!("forest/way/{STAND_WAY}/0").parse().unwrap()
}

fn geo(map: &Map, x: f64, y: f64) -> (f64, f64) {
    MapGeo::new(&map.load()).unwrap().to_geo(x, y).unwrap()
}

/// Writes an edit of the forest object `object`, pinned as it is.
fn edit(map: &Map, object: &PlacedObject, action: ObjectAction) {
    let mut edits = ObjectEdits::load(&map.proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: object.id.clone().unwrap(),
            generated_model: object.model.clone(),
            generated_at: geo(map, object.x, object.y),
            generated_yaw_deg: object.yaw.to_degrees(),
            edit: action,
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
}

fn stand_of_map(generated: &Generated) -> PlacedObject {
    objects(generated)
        .into_iter()
        .find(|(o, ..)| o.id == Some(mapped_stand_id()))
        .unwrap()
        .0
        .clone()
}

#[test]
fn the_default_build_has_plants_forest_objects_and_rocks() {
    let map = Map::new(ALL);
    write_rock_models(&map.env, 0.0, "");
    let mut project = map.load();
    project.rocks.density = 4.0;
    project.save(&map.proj).unwrap();
    map.build(Stages::default());
    let report = map.report();
    for (section, count) in [
        ("vegetation", &report["vegetation"]["trees"]),
        ("rocks", &report["rocks"]["stones"]["total"]),
    ] {
        assert!(count.as_u64().is_some_and(|n| n > 0), "{section}: {count}");
    }
    let generated = map.generate(Stages::default());
    assert_ne!(generated.forestry.objects, []);
    assert!(!generated.vegetation.is_empty() && !generated.rocks.objects.is_empty());
}

/// A lake of the map of [`everything`], as the box of its corners.
const LAKE: (f64, f64, f64, f64) = (300.0, 160.0, 350.0, 210.0);

/// A map with every stage of the release in it: a forest over all of it, a river with a stream that runs into it, a lake, a road
/// over the river and a railway.
fn everything() -> Map {
    let map = Map::new(ALL);
    write_rock_models(&map.env, 0.0, "");
    std::fs::write(map.proj.join("dem/flat.tif"), dem(0.02, FLAT_M)).unwrap();
    let mut nodes: Vec<(i64, f64, f64)> = Vec::new();
    let mut ways = Vec::new();
    let mut way = |id: i64, line: &[(i64, f64, f64)], tags: &[(&'static str, &'static str)]| {
        for &(node, x, y) in line {
            if !nodes.iter().any(|&(have, ..)| have == node) {
                nodes.push((node, lat_of(y), lon_of(x)));
            }
        }
        ways.push((
            id,
            line.iter().map(|n| n.0).collect::<Vec<_>>(),
            tags.to_vec(),
        ));
    };
    let ring = |first: i64, (x0, y0, x1, y1): (f64, f64, f64, f64)| {
        [
            (first, x0, y0),
            (first + 1, x1, y0),
            (first + 2, x1, y1),
            (first + 3, x0, y1),
            (first, x0, y0),
        ]
    };
    way(
        60,
        &ring(100, (60.0, 60.0, 940.0, 940.0)),
        &[("landuse", "forest"), ("leaf_type", "needleleaved")],
    );
    way(61, &ring(110, LAKE), &[("natural", "water")]);
    way(
        10,
        &[
            (1, 980.0, 520.0),
            (2, 760.0, 490.0),
            (3, 500.0, 505.0),
            (4, 20.0, 480.0),
        ],
        &[("waterway", "river")],
    );
    way(
        11,
        &[(5, 860.0, 860.0), (6, 700.0, 700.0), (3, 500.0, 505.0)],
        &[("waterway", "stream")],
    );
    let road = [("highway", "tertiary"), ("surface", "asphalt")];
    let bridge = [road[0], road[1], ("bridge", "yes"), ("layer", "1")];
    way(
        20,
        &[(7, 420.0, 20.0), (8, 420.0, 300.0), (9, 420.0, 475.0)],
        &road,
    );
    way(21, &[(9, 420.0, 475.0), (10, 420.0, 525.0)], &bridge);
    way(22, &[(10, 420.0, 525.0), (11, 420.0, 980.0)], &road);
    way(
        30,
        &[(12, 20.0, 300.0), (8, 420.0, 300.0), (13, 980.0, 300.0)],
        &[("railway", "rail")],
    );
    std::fs::write(map.proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut project = map.load();
    project.rocks.density = 4.0;
    project.save(&map.proj).unwrap();
    // the copy is of the map this one replaces
    naves_export::osm_import::import(&map.proj, &project, true).unwrap();
    map
}

/// Every file below the build folder of `map`.
fn built_files(map: &Map) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut open = vec![map.proj.join("build")];
    while let Some(at) = open.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                found.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    found
}

#[test]
fn the_default_stages_build_water_with_nothing_standing_in_it() {
    let map = everything();
    map.build(Stages::DEFAULT);
    let files = built_files(&map);
    let built = map.generate(Stages::DEFAULT);

    let water = built.water_report.as_ref().unwrap();
    assert!(
        water.rivers.water_km > 0.8 && water.streams.water_km > 0.2,
        "{water:?}"
    );
    assert_eq!((water.lakes, water.lakes_with_plane), (1, 1));
    assert!(built.rail.is_some());
    let sheets = laid_water(&built);
    // the lake lies on a slope, so that its upper side inside the outline may be dry
    let level = built
        .objects
        .iter()
        .zip(&built.heights)
        .find(|(object, _)| object.model.contains("\\lake_"))
        .map(|(_, height)| f64::from(*height) + PLANE_ORIGIN_BELOW_SURFACE_M)
        .unwrap();
    let middle = (f64::midpoint(LAKE.0, LAKE.2), f64::midpoint(LAKE.1, LAKE.3));
    assert!(built.heightmap.sample_game(middle.0, middle.1) < level - 1.0);
    let mut stands = 0;
    for (what, objects) in [
        ("plant", &built.vegetation),
        ("forest object", &built.forestry.objects),
        ("rock", &built.rocks.objects),
    ] {
        assert_ne!(objects.len(), 0, "no {what} at all");
        for o in objects {
            let at = (o.x, o.y);
            let ground = built.heightmap.sample_game(o.x, o.y);
            let wet = sheets
                .iter()
                .filter_map(|sheet| sheet.surface_at(at))
                .any(|surface| surface > ground);
            let in_lake =
                LAKE.0 < o.x && o.x < LAKE.2 && LAKE.1 < o.y && o.y < LAKE.3 && ground < level;
            assert!(
                !wet && !in_lake,
                "{what} {} stands in the water at {at:?}",
                o.model
            );
            stands += 1;
        }
    }
    assert!(stands > 1000, "{stands}");

    map.build(Stages::DEFAULT);
    let again = built_files(&map);
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        again.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &files {
        assert!(again.get(path) == Some(bytes), "{} differs", path.display());
    }
}

#[test]
fn a_generation_that_is_asked_to_stop_ends_there_without_a_result() {
    let map = everything();
    let project = map.load();
    // the last line of the progress before the stop, and how many lines may follow until it is seen
    for at in [
        "Reading the elevation data",
        "Placing the roads",
        "Shaping the terrain to the roads",
        "Deciding the ground",
        "Planting the vegetation",
        "Placing the stones",
    ] {
        let stop = Stop::new();
        let after = std::cell::RefCell::new(None::<Vec<String>>);
        let progress = |line: &str| {
            let mut after = after.borrow_mut();
            if let Some(after) = after.as_mut() {
                after.push(line.to_owned());
            } else if line == at {
                stop.ask();
                *after = Some(Vec::new());
            }
        };
        let source = None;
        let made = generate_until(
            &map.proj,
            &project,
            &map.env.tools(),
            Stages::DEFAULT,
            source,
            &stop,
            &progress,
        );
        assert!(matches!(made, Err(BuildError::Stopped(_))), "{at}");
        let after = after.into_inner().unwrap();
        assert!(after.len() <= 3, "it went on after {at}: {after:?}");
    }
}

#[test]
fn a_build_that_is_asked_to_stop_leaves_the_last_one_as_it_is() {
    let map = everything();
    map.build(Stages::DEFAULT);
    let files = built_files(&map);
    let stop = Stop::new();
    let progress = |line: &str| {
        if line == "Checking the roads" {
            stop.ask();
        }
    };
    let made = build_until(
        &map.proj,
        &map.env.tools(),
        Stages::DEFAULT,
        &stop,
        &progress,
    );
    assert!(matches!(made, Err(BuildError::Stopped(_))));
    assert!(
        files == built_files(&map),
        "files of the last build changed"
    );
}

/// Without the plant archive a project still generates, without the vegetation; a build says what it needs.
#[test]
fn without_the_plants_it_generates_and_the_build_says_why_it_fails() {
    let map = Map::new(ALL);
    std::fs::remove_file(map.env.server.join("addons/plants.pbo")).unwrap();
    let generated = map.generate(Stages::default());
    assert_eq!(generated.vegetation, []);
    assert_eq!(generated.forestry.objects, []);
    assert_eq!(generated.rocks.objects, []);
    let warning = generated
        .warnings
        .iter()
        .find(|w| w.contains("plants.pbo"))
        .unwrap();
    assert!(warning.contains("DAYZ_SERVER"), "{warning}");
    let error = build_with(&map.proj, &map.env.tools(), Stages::default(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("plants.pbo") && error.contains("DAYZ_SERVER"),
        "{error}"
    );
    assert!(!map.proj.join("build").exists());
}

/// Lists the tree cover file `name`, which is `bytes`, or is not there.
fn list_cover(map: &Map, name: &str, bytes: Option<&[u8]>) {
    let mut project = map.load();
    let path = PathBuf::from("treecover").join(name);
    if let Some(bytes) = bytes {
        std::fs::create_dir_all(map.proj.join("treecover")).unwrap();
        std::fs::write(map.proj.join(&path), bytes).unwrap();
    }
    project.sources.tree_cover = vec![TreeCoverFile {
        path,
        attribution: "Credit of the cover".to_string(),
        licence: "CC0".to_string(),
        non_commercial: false,
        low_growth: false,
    }];
    project.save(&map.proj).unwrap();
}

/// A project with a listed tree cover file that is gone or damaged still generates, without the vegetation; a build
/// names the file and stops.
#[test]
fn without_a_listed_tree_cover_file_it_generates_and_the_build_names_it() {
    let map = Map::new(ALL);
    for (name, bytes) in [("gone.tif", None), ("broken.tif", Some(&b"no tiff"[..]))] {
        list_cover(&map, name, bytes);
        let generated = map.generate(Stages::default());
        assert!(!generated.objects.is_empty(), "the roads are there");
        assert_eq!(generated.vegetation, []);
        assert_eq!(generated.forestry.objects, []);
        assert_eq!(generated.rocks.objects, []);
        assert_eq!(generated.used_tree_cover, []);
        let warning = generated
            .warnings
            .iter()
            .find(|w| w.contains(name))
            .unwrap();
        assert!(warning.contains("left out"), "{warning}");
        let error = build_with(&map.proj, &map.env.tools(), Stages::default(), &|_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains(name), "{error}");
        assert!(!map.proj.join("build").exists());
    }
}

fn no_densities(project: &mut Project) {
    project.vegetation.density = 0.0;
    project.rocks.density = 0.0;
    project.forest_objects = ForestObjectSettings {
        hunting_stand: 0.0,
        feed_shack: 0.0,
        feed_rack: 0.0,
        beetle_trap: 0.0,
        anthill: 0.0,
        wood_piles: 0.0,
    };
}

/// Moves a tree of `built` by 6 m to the east and gives back the tree as it was and its new place.
fn move_a_tree(map: &Map, built: &Generated) -> (PlacedObject, (f64, f64)) {
    let tree = built.vegetation.first().unwrap().clone();
    let to = (tree.x + 6.0, tree.y);
    let action = ObjectAction::Moved {
        at: geo(map, to.0, to.1),
        yaw_deg: 30.0,
    };
    edit(map, &tree, action);
    (tree, to)
}

/// While the plants are left out, the edits of trees wait in their file like those of the forest objects: no tree
/// stands alone and none is reported as lost.
#[test]
fn edits_of_trees_wait_while_the_plants_are_left_out() {
    let map = Map::new(ALL);
    let built = map.generate(Stages::default());
    move_a_tree(&map, &built);
    let model = built.vegetation.first().unwrap().model.clone();
    let [replaced, deleted] = [1, 2].map(|part| {
        let at = built.vegetation.len() * part / 3;
        built.vegetation.get(at).unwrap().clone()
    });
    edit(&map, &replaced, ObjectAction::Replaced { model });
    edit(&map, &deleted, ObjectAction::Deleted);
    let warning = "3 edit(s) of trees wait until the vegetation is built";
    let waits = |generated: &Generated| {
        assert!(
            generated.warnings.iter().any(|w| w == warning),
            "{:?}",
            generated.warnings
        );
        let orphan = |v: &naves_core::validate::Violation| v.rule == Rule::OrphanedEdit;
        assert!(!generated.violations.iter().any(orphan));
        assert!(
            generated
                .objects
                .iter()
                .all(|o| !o.model.contains("\\plants"))
        );
        assert_eq!(generated.objects_report.edited, 0);
    };

    let plants = map.env.server.join("addons/plants.pbo");
    let bytes = std::fs::read(&plants).unwrap();
    std::fs::remove_file(&plants).unwrap();
    waits(&map.generate(Stages::default()));
    std::fs::write(&plants, bytes).unwrap();
    list_cover(&map, "gone.tif", None);
    waits(&map.generate(Stages::default()));

    let mut project = map.load();
    project.sources.tree_cover.clear();
    project.save(&map.proj).unwrap();
    let applied = map.generate(Stages::default());
    assert!(!applied.warnings.iter().any(|w| w == warning));
    assert_eq!(applied.objects_report.edited, 3);
}

/// A tree the user moved stays at a density of 0 too, so its archive is needed: the build says so before any work. A
/// tree that was taken away needs nothing.
#[test]
fn a_moved_tree_needs_the_plant_archive_at_a_density_of_0() {
    let map = Map::new(ALL);
    let built = map.generate(Stages::default());
    let gone = built.vegetation.last().unwrap().clone();
    edit(&map, &gone, ObjectAction::Deleted);
    let mut project = map.load();
    no_densities(&mut project);
    project.save(&map.proj).unwrap();
    let plants = map.env.server.join("addons/plants.pbo");
    let bytes = std::fs::read(&plants).unwrap();
    std::fs::remove_file(&plants).unwrap();
    map.build(Stages::default());

    let (tree, to) = move_a_tree(&map, &built);
    std::fs::remove_dir_all(map.proj.join("build")).unwrap();
    let steps = std::sync::Mutex::new(Vec::new());
    let progress = |line: &str| steps.lock().unwrap().push(line.to_owned());
    let error = build_with(&map.proj, &map.env.tools(), Stages::default(), &progress).unwrap_err();
    assert!(matches!(error, BuildError::NoPlants(_)), "{error}");
    assert_eq!(*steps.lock().unwrap(), ["Loading the project"]);
    let waiting = map.generate(Stages::default());
    assert_eq!(waiting.vegetation, []);
    let says = |text: &str| waiting.warnings.iter().any(|w| w.contains(text));
    assert!(says("plants.pbo") && says("2 edit(s) of trees wait"));

    std::fs::write(&plants, bytes).unwrap();
    map.build(Stages::default());
    let alone = map.generate(Stages::default()).vegetation;
    assert_eq!(alone.len(), 1);
    let kept = alone.first().unwrap();
    assert_eq!(kept.model, tree.model);
    assert!((kept.x - to.0).hypot(kept.y - to.1) < 0.05, "{kept:?}");
}

/// Trees that the user replaced with our own bushes are bushes to the stones between them, also when the game's plants are
/// not there at a density of 0.
#[test]
fn stones_know_our_bushes_without_the_games_plants() {
    let map = Map::new(ALL);
    write_rock_models(&map.env, 0.0, "");
    let built = map.generate(Stages::default());
    let mut edits = ObjectEdits::load(&map.proj).unwrap();
    for plant in built.vegetation.iter().step_by(3) {
        edits
            .set_object_edit(NewObjectEdit {
                object: plant.id.clone().unwrap(),
                generated_model: plant.model.clone(),
                generated_at: geo(&map, plant.x, plant.y),
                generated_yaw_deg: plant.yaw.to_degrees(),
                edit: ObjectAction::Replaced {
                    model: LIBRARY[0].path.to_owned(),
                },
                by: By::User,
            })
            .unwrap();
    }
    edits.save(&map.proj).unwrap();
    let mut project = map.load();
    no_densities(&mut project);
    project.rocks.density = 4.0;
    project.save(&map.proj).unwrap();
    let with = map.generate(Stages::default());
    std::fs::remove_file(map.env.server.join("addons/plants.pbo")).unwrap();
    let without = map.generate(Stages::default());
    assert!(without.vegetation.len() > 100 && without.rocks.objects.len() > 100);
    assert_eq!(without.vegetation, with.vegetation);
    assert!(without.rocks.objects == with.rocks.objects, "other stones");
}

/// With every density at 0 nothing of the game's plants is needed: neither their archive nor the tree cover file.
/// The mapped stand and feeding place are still built.
#[test]
fn a_map_without_plants_needs_no_plant_archive_and_no_tree_cover() {
    let map = Map::new(ALL);
    std::fs::remove_file(map.env.server.join("addons/plants.pbo")).unwrap();
    list_cover(&map, "gone.tif", None);
    let mut project = map.load();
    no_densities(&mut project);
    project.save(&map.proj).unwrap();
    let out = build_with(&map.proj, &map.env.tools(), Stages::default(), &|_| {}).unwrap();
    assert!(
        out.warnings.iter().any(|w| w.contains("gone.tif")),
        "{:?}",
        out.warnings
    );
    assert!(
        !out.warnings.iter().any(|w| w.contains("left out")),
        "{:?}",
        out.warnings
    );
    // every listed file is credited, used or not
    let credits = std::fs::read_to_string(out.mod_dir.join("ATTRIBUTION.txt")).unwrap();
    assert!(credits.contains("Credit of the cover"), "{credits}");
    let report = map.report();
    assert_eq!(report["vegetation"]["trees"], 0);
    assert!(!report["violations"].to_string().contains("vegetation_"));
    let generated = map.generate(Stages::default());
    assert_eq!(generated.forestry.objects.len(), 2);
    // rocks still go by the tree cover
    project.rocks.density = 1.0;
    project.save(&map.proj).unwrap();
    let error = build_with(&map.proj, &map.env.tools(), Stages::default(), &|_| {}).unwrap_err();
    assert!(error.to_string().contains("gone.tif"), "{error}");
}

#[test]
fn switched_off_the_world_and_mission_are_unchanged() {
    // the release has the stage on; off is tested here
    assert!(Stages::default().forest_objects);
    let with = Map::new(ALL);
    let without = Map::new(Opts {
        mapped: false,
        ..ALL
    });
    let result = |map: &Map, stages: Stages| {
        let mission = map.build(stages);
        (
            map.staged("test.wrp"),
            map.config(),
            std::fs::read_to_string(mission.join("mapgrouppos.xml")).ok(),
        )
    };
    let before = result(&without, off());
    assert_eq!(result(&with, off()), before);
    assert!(with.report().get("forest_objects").is_none());
    let generated = with.generate(off());
    assert_eq!(generated.forestry.objects, []);
    assert!(generated.forestry_report.is_none());
    // without the vegetation there is no forest outline: the switch has no effect
    let alone = Stages {
        forest_objects: true,
        ..Stages::NO_PLANTS
    };
    assert_eq!(result(&with, alone), result(&with, Stages::NO_PLANTS));
    assert!(with.generate(alone).forestry_report.is_none());
}

/// With the stage off, edits of forest objects that move, replace and delete change no byte of the world, the
/// config or the mission.
#[test]
fn switched_off_edits_leave_the_world_and_mission_unchanged() {
    let map = Map::new(ALL);
    write_proto(&map);
    let built = map.generate(on());
    let result = |map: &Map| {
        let mission = map.build(off());
        (map.staged("test.wrp"), map.config(), files_below(&mission))
    };
    let without = result(&map);
    assert!(
        without.2.contains_key("mapgrouppos.xml"),
        "{:?}",
        without.2.keys()
    );
    let stand = stand_of_map(&built);
    edit(
        &map,
        &stand,
        ObjectAction::Moved {
            at: geo(&map, stand.x + 40.0, stand.y),
            yaw_deg: 30.0,
        },
    );
    let shack = of_kind(&built, ObjectKind::Shack).swap_remove(0);
    edit(
        &map,
        &shack,
        ObjectAction::Replaced {
            model: ROCK.to_string(),
        },
    );
    let other = of_kind(&built, ObjectKind::Rack).swap_remove(0);
    edit(&map, &other, ObjectAction::Deleted);
    let with = result(&map);
    assert!(with.0 == without.0, "the world differs");
    assert_eq!(with.1, without.1);
    assert_eq!(with.2, without.2);
}

/// Every file below `dir` with its bytes, by its path within.
fn files_below(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(at) = open.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().display().to_string();
                found.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    found
}

/// The loot groups of the server's mission: the stands and shacks.
fn write_proto(map: &Map) {
    let proto = "<group name=\"Land_Misc_DeerStand1\"/><group name=\"Land_Misc_DeerStand2\"/>\
                 <group name=\"Land_Misc_FeedShack\"/>";
    std::fs::write(
        map.env
            .server
            .join("mpmissions/dayzOffline.enoch/mapgroupproto.xml"),
        format!("<prototype>{proto}</prototype>\n"),
    )
    .unwrap();
}

#[test]
fn the_written_position_is_the_zero_plus_the_centre() {
    let map = Map::new(ALL);
    let generated = map.generate(on());
    map.build(on());
    let world = map.world();
    let built = objects(&generated);
    let kinds: BTreeSet<&str> = built.iter().map(|(o, ..)| o.model.as_str()).collect();
    assert!(kinds.len() >= 4, "{kinds:?}");
    let records = world
        .get(generated.objects.len()..generated.objects.len() + built.len())
        .unwrap();
    for (record, &(object, zero, tilt)) in records.iter().zip(&built) {
        assert_eq!(record.model, object.model);
        let expected = kept::to_centre(plant_transform(object, zero, tilt), CENTRE_OF);
        assert!(
            kept::same(record.transform, expected),
            "{object:?}: {:?}, expected {expected:?}",
            record.transform
        );
    }
    // a turned shack on the slope stands upright with its zero near the ground, an anthill leans with it
    let shack = of_kind(&generated, ObjectKind::Shack);
    assert!(!shack.is_empty(), "{built:?}");
    assert!(shack.iter().any(|o| o.yaw.sin().abs() > 0.1), "{shack:?}");
    for &(object, zero, tilt) in &built {
        let ground = generated.heightmap.sample_game(object.x, object.y);
        assert!(f64::from(zero) <= ground + 0.01, "{object:?}");
        assert!(ground - f64::from(zero) < 1.5, "{object:?}");
        if model_of(object).kind == ObjectKind::Anthill {
            assert!(tilt.angle > 0.02, "{object:?} {tilt:?}");
        } else {
            assert!(tilt.angle.abs() < 1e-12, "{object:?}");
        }
    }
}

/// Whether `p` lies in the ring (ray cast).
fn inside(ring: &[(f64, f64)], p: (f64, f64)) -> bool {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|&(a, b)| {
            (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0)
        })
        .count()
        % 2
        == 1
}

/// The distance from `p` to the segment `a`-`b`.
fn distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

#[test]
fn no_trunk_in_what_an_object_keeps_free() {
    let map = Map::new(ALL);
    let generated = map.generate(on());
    let trunks: Vec<(f64, f64)> = generated
        .vegetation
        .iter()
        .filter(|o| o.model.contains("\\t_"))
        .map(|o| (o.x, o.y))
        .collect();
    assert!(trunks.len() > 1000, "{}", trunks.len());
    for (object, ..) in objects(&generated) {
        for shape in kept_free(&as_forest_object(object)) {
            let Outline::Ring { outer, .. } = &shape.outline else {
                panic!("{shape:?}");
            };
            let near = trunks.iter().find(|&&at| {
                inside(outer, at)
                    || outer
                        .iter()
                        .zip(outer.iter().cycle().skip(1))
                        .any(|(&a, &b)| distance(at, a, b) < shape.trees_m - 0.01)
            });
            assert_eq!(near, None, "{object:?} {shape:?}");
        }
    }
}

/// The fills place their plants without the objects and only take the blocked ones away afterwards (design 7):
/// nothing outside what is kept free changes, and nothing fills in.
#[test]
fn the_objects_only_take_plants_away_where_they_keep_free() {
    let map = Map::new(ALL);
    let with = map.generate(on());
    let without = map.generate(off());
    let shapes: Vec<_> = objects(&with)
        .iter()
        .flat_map(|(object, ..)| kept_free(&as_forest_object(object)))
        .collect();
    let key = |o: &PlacedObject| {
        (
            o.model.clone(),
            o.x.to_bits(),
            o.y.to_bits(),
            o.yaw.to_bits(),
            o.scale.to_bits(),
        )
    };
    let all: BTreeSet<_> = without.vegetation.iter().map(&key).collect();
    let left: BTreeSet<_> = with.vegetation.iter().map(&key).collect();
    let new: Vec<_> = left.difference(&all).collect();
    assert!(
        new.is_empty(),
        "{} plants are new: {:?}",
        new.len(),
        new.first()
    );
    let gone: Vec<&PlacedObject> = without
        .vegetation
        .iter()
        .filter(|o| !left.contains(&key(o)))
        .collect();
    assert_ne!(gone.first(), None);
    for plant in gone {
        let at = (plant.x, plant.y);
        let kept = shapes.iter().any(|shape| {
            let Outline::Ring { outer, .. } = &shape.outline else {
                panic!("{shape:?}");
            };
            // (the bushes lie in a folder of their own)
            let keep = if plant.model.contains("\\bush\\") {
                shape.bushes_m
            } else {
                shape.trees_m
            };
            keep > 0.0
                && (inside(outer, at)
                    || outer
                        .iter()
                        .zip(outer.iter().cycle().skip(1))
                        .any(|(&a, &b)| distance(at, a, b) < keep + 0.01))
        });
        assert!(kept, "{plant:?} is missing outside every kept shape");
    }
}

/// The user's edits of trees come after the plants are taken away: a tree moved into the view of a stand stays, and
/// the report counts the plants that stand.
#[test]
fn a_tree_moved_into_the_view_of_a_stand_stays() {
    let map = Map::new(ALL);
    let built = map.generate(on());
    let stand = stand_of_map(&built);
    let view = kept_free(&as_forest_object(&stand))
        .into_iter()
        .find(|shape| shape.kind == KeepKind::StandView)
        .unwrap();
    let Outline::Ring { outer, .. } = view.outline else {
        panic!("{view:?}");
    };
    // the middle of the view: its points go from the stand along the arc
    let n = f64::from(u32::try_from(outer.len()).unwrap());
    let to = outer
        .iter()
        .fold((0.0, 0.0), |sum, p| (sum.0 + p.0 / n, sum.1 + p.1 / n));
    let tree = built
        .vegetation
        .iter()
        .find(|o| o.model.contains("\\t_") && (o.x - to.0).hypot(o.y - to.1) > 50.0)
        .unwrap();
    edit(
        &map,
        tree,
        ObjectAction::Moved {
            at: geo(&map, to.0, to.1),
            yaw_deg: 0.0,
        },
    );
    let edited = map.generate(on());
    assert!(
        edited
            .vegetation
            .iter()
            .any(|o| o.id == tree.id && (o.x - to.0).hypot(o.y - to.1) < 0.05),
        "the moved tree is gone"
    );
    let report = edited.vegetation_report.unwrap();
    assert_eq!(report.trees, edited.vegetation.len());
    assert_eq!(report.by_fill.values().sum::<usize>(), report.trees);
    assert_eq!(report.by_band.values().sum::<usize>(), report.trees);
}

/// A tree of the map without the objects that the build with them takes away from a view, with a plant within
/// 3 m that stays.
fn cleared_tree(with: &Generated, without: &Generated) -> PlacedObject {
    let left: BTreeSet<_> = with.vegetation.iter().map(|o| o.id.clone()).collect();
    without
        .vegetation
        .iter()
        .find(|tree| {
            tree.model.contains("\\t_")
                && !left.contains(&tree.id)
                && with
                    .vegetation
                    .iter()
                    .any(|o| (o.x - tree.x).hypot(o.y - tree.y) < 2.9)
        })
        .unwrap()
        .clone()
}

fn no_orphans(generated: &Generated) {
    let orphan = generated
        .violations
        .iter()
        .find(|v| v.rule == Rule::OrphanedEdit);
    assert_eq!(orphan, None);
}

/// The edits are matched before the plants are taken away: the deletion of a tree that a view takes finds its tree
/// and takes no other plant.
#[test]
fn a_deleted_tree_in_a_view_is_found_and_takes_nothing_else() {
    let map = Map::new(ALL);
    let (before, without) = (map.generate(on()), map.generate(off()));
    edit(
        &map,
        &cleared_tree(&before, &without),
        ObjectAction::Deleted,
    );
    let after = map.generate(on());
    no_orphans(&after);
    assert_eq!(after.vegetation, before.vegetation);
    assert_eq!(after.vegetation_heights, before.vegetation_heights);
    assert_eq!(after.vegetation_report, before.vegetation_report);
}

#[test]
fn a_tree_moved_out_of_a_view_is_the_same_tree() {
    let map = Map::new(ALL);
    let (before, without) = (map.generate(on()), map.generate(off()));
    let tree = cleared_tree(&before, &without);
    let to = (tree.x + 40.0, tree.y);
    edit(
        &map,
        &tree,
        ObjectAction::Moved {
            at: geo(&map, to.0, to.1),
            yaw_deg: 0.0,
        },
    );
    let after = map.generate(on());
    no_orphans(&after);
    let moved = after.vegetation.iter().find(|o| o.id == tree.id).unwrap();
    assert!((moved.x - to.0).hypot(moved.y - to.1) < 0.05, "{moved:?}");
    assert_eq!((&moved.model, moved.scale), (&tree.model, tree.scale));
    // every other plant, and its height, is as it was
    let others = |g: &Generated| -> Vec<(PlacedObject, u32)> {
        assert_eq!(g.vegetation.len(), g.vegetation_heights.len());
        g.vegetation
            .iter()
            .zip(&g.vegetation_heights)
            .filter(|(o, _)| o.id != tree.id)
            .map(|(o, h)| (o.clone(), h.to_bits()))
            .collect()
    };
    assert_eq!(others(&after), others(&before));
    let report = after.vegetation_report.as_ref().unwrap();
    assert_eq!(report.trees, before.vegetation.len() + 1);
}

/// The stand of a trap is decided by the models of the `forest` fill, however their paths are separated.
#[test]
fn traps_know_the_models_of_a_fill_with_any_separator() {
    let map = Map::new(ALL);
    let mut p = map.load();
    p.fills.push(FillSetting {
        id: "forest".into(),
        form: FillForm::Tree,
        spacing_m: 4.0,
        density_per_ha: 400.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (1.0, 1.0),
        tilt_deg: 0.0,
        models: BTreeMap::new(),
    });
    for birch in [
        "dz\\plants\\tree\\t_betulapendula_2f.p3d",
        "dz/plants/tree/t_betulapendula_2f.p3d",
    ] {
        p.fills[0].models = BTreeMap::from([(birch.to_owned(), 1.0)]);
        p.save(&map.proj).unwrap();
        let generated = map.generate(on());
        assert_eq!(of_kind(&generated, ObjectKind::Trap), [], "{birch}");
        assert_ne!(of_kind(&generated, ObjectKind::Stand), []);
    }
}

/// A dead model of a preset of trees keeps the distance of a tree, not that of a bush.
#[test]
fn a_fill_of_dead_trees_keeps_the_distance_of_trees() {
    let map = Map::new(ALL);
    let dead = read_tags(SHIPPED_TAGS)
        .unwrap()
        .into_iter()
        .find(|(path, t)| t.kind == Kind::Dead && path.starts_with("dz\\plants\\"))
        .unwrap()
        .0;
    let mut p = map.load();
    p.fills.push(FillSetting {
        id: "forest".into(),
        form: FillForm::Tree,
        spacing_m: 4.0,
        density_per_ha: 400.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (1.0, 1.0),
        tilt_deg: 0.0,
        models: BTreeMap::from([(dead.clone(), 1.0)]),
    });
    p.save(&map.proj).unwrap();
    let (with, without) = (map.generate(on()), map.generate(off()));
    let views: Vec<_> = objects(&with)
        .iter()
        .flat_map(|(object, ..)| kept_free(&as_forest_object(object)))
        .filter(|shape| shape.kind == KeepKind::StandView)
        .collect();
    assert_ne!(views.len(), 0);
    let in_view = |g: &Generated| {
        g.vegetation
            .iter()
            .filter(|o| o.model.eq_ignore_ascii_case(&dead))
            .filter(|o| {
                views.iter().any(|shape| match &shape.outline {
                    Outline::Ring { outer, .. } => inside(outer, (o.x, o.y)),
                    Outline::Strip { .. } => false,
                })
            })
            .count()
    };
    assert_ne!(in_view(&without), 0);
    assert_eq!(in_view(&with), 0);
}

#[test]
fn a_map_without_forest_or_osm_builds() {
    for opts in [
        Opts {
            forest: false,
            mapped: false,
            ..ALL
        },
        Opts {
            osm: false,
            forest: false,
            mapped: false,
            ..ALL
        },
    ] {
        let map = Map::new(opts);
        // nothing is placed, so no archive of the models is needed
        std::fs::remove_dir_all(map.env.steam.join("steamapps/common/DayZ/Addons")).unwrap();
        let generated = map.generate(on());
        assert_eq!(generated.forestry.objects, []);
        map.build(on());
        let report = map.report();
        assert_eq!(report["forest_objects"]["hunting_stand"]["random"], 0);
        assert!(!map.config().contains("DZ_Structures_Residential"));
    }
}

#[test]
fn traps_stand_among_conifers_only() {
    let needle = Map::new(ALL).generate(on());
    assert_ne!(of_kind(&needle, ObjectKind::Trap), []);
    let broad = Map::new(Opts {
        leaf: "broadleaved",
        ..ALL
    })
    .generate(on());
    assert_eq!(of_kind(&broad, ObjectKind::Trap), []);
    assert_ne!(of_kind(&broad, ObjectKind::Stand), []);
}

#[test]
fn edits_wait_while_the_stage_is_off() {
    let map = Map::new(ALL);
    let built = map.generate(on());
    let stand = stand_of_map(&built);
    let other = of_kind(&built, ObjectKind::Anthill).swap_remove(0);
    edit(
        &map,
        &stand,
        ObjectAction::Moved {
            at: geo(&map, stand.x + 6.0, stand.y),
            yaw_deg: 30.0,
        },
    );
    edit(&map, &other, ObjectAction::Deleted);
    let file = std::fs::read(map.proj.join("edits/objects.toml")).unwrap();
    let warning = "2 edit(s) of forest objects wait until forest objects are built";

    for stages in [off(), Stages::NO_PLANTS] {
        let waiting = map.generate(stages);
        assert!(
            waiting.warnings.iter().any(|w| w == warning),
            "{:?}",
            waiting.warnings
        );
        assert!(
            waiting
                .violations
                .iter()
                .all(|v| v.rule != Rule::OrphanedEdit)
        );
        assert_eq!(waiting.objects_report.edited, 0);
        assert_eq!(waiting.forestry.objects, []);
        assert!(
            waiting
                .objects
                .iter()
                .all(|o| forest_model(&o.model).is_none())
        );
    }
    assert_eq!(
        std::fs::read(map.proj.join("edits/objects.toml")).unwrap(),
        file
    );

    let applied = map.generate(on());
    assert!(!applied.warnings.iter().any(|w| w == warning));
    assert_eq!(applied.objects_report.edited, 2);
    let moved = stand_of_map(&applied);
    assert!(
        (moved.x - stand.x - 6.0).hypot(moved.y - stand.y) < 0.05,
        "{moved:?}"
    );
    assert!(objects(&applied).iter().all(|(o, ..)| o.id != other.id));
}

#[test]
fn an_edit_of_a_mapped_object_that_is_gone_is_reported() {
    let map = Map::new(ALL);
    let mut gone = stand_of_map(&map.generate(on()));
    gone.id = Some("forest/way/999/0".parse().unwrap());
    edit(
        &map,
        &gone,
        ObjectAction::Moved {
            at: geo(&map, 500.0, 500.0),
            yaw_deg: 0.0,
        },
    );
    let generated = map.generate(on());
    let found: Vec<&str> = generated
        .violations
        .iter()
        .filter(|v| v.rule == Rule::OrphanedEdit)
        .map(|v| v.message.as_str())
        .collect();
    assert_eq!(
        found,
        [
            "The edit of forest/way/999/0 has lost its forest object or puts it where it cannot be built; it is kept \
          in the file"
        ]
    );
}

#[test]
fn a_model_in_place_of_a_forest_object_stands_on_its_zero() {
    let map = Map::new(ALL);
    let stand = stand_of_map(&map.generate(on()));
    edit(
        &map,
        &stand,
        ObjectAction::Replaced {
            model: ROCK.to_string(),
        },
    );
    let generated = map.generate(on());
    map.build(on());
    let (i, (object, zero, tilt)) = objects(&generated)
        .into_iter()
        .enumerate()
        .find(|(_, (o, ..))| o.model == ROCK)
        .unwrap();
    let ground = generated.heightmap.sample_game(object.x, object.y);
    assert!((f64::from(zero) - ground).abs() < 1e-3);
    let expected = kept::to_centre(plant_transform(object, zero, tilt), CENTRE_OF);
    let record = map.world().swap_remove(generated.objects.len() + i);
    assert!(kept::same(record.transform, expected), "{record:?}");
    // the same without the whole build: nothing of this preset is positioned as the build's own
    assert!(!has_own_origin(
        None,
        Some(FOREST_PRESET),
        "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d"
    ));
}

#[test]
fn a_mapped_object_without_a_free_place_is_a_finding() {
    let map = Map::new(Opts {
        built_over: true,
        ..ALL
    });
    let generated = map.generate(on());
    let found: Vec<&str> = generated
        .violations
        .iter()
        .filter(|v| v.rule == Rule::ForestObjectLeftOut)
        .map(|v| v.message.as_str())
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("way 70"), "{found:?}");
    assert_eq!(generated.forestry_report.unwrap().hunting_stand.left_out, 1);
    // an edit of it builds it all the same, and it is no finding any more
    let mut stand = stand_of_map(&Map::new(ALL).generate(on()));
    (stand.x, stand.y) = (300.0, 250.0);
    edit(
        &map,
        &stand,
        ObjectAction::Moved {
            at: geo(&map, 300.0, 250.0),
            yaw_deg: 0.0,
        },
    );
    let edited = map.generate(on());
    assert!(
        edited
            .violations
            .iter()
            .all(|v| v.rule != Rule::ForestObjectLeftOut)
    );
    stand_of_map(&edited);
}

#[test]
fn the_report_counts_each_kind() {
    let map = Map::new(ALL);
    map.build(on());
    let generated = map.generate(on());
    let report = map.report();
    let section = report.get("forest_objects").unwrap();
    for (name, kind) in [
        ("hunting_stand", ObjectKind::Stand),
        ("feed_shack", ObjectKind::Shack),
        ("feed_rack", ObjectKind::Rack),
        ("beetle_trap", ObjectKind::Trap),
        ("anthill", ObjectKind::Anthill),
    ] {
        let count = |key: &str| section[name][key].as_u64().unwrap();
        assert!(count("wanted") > 0, "{name}: {section}");
        let placed = of_kind(&generated, kind).len() as u64;
        assert!(placed > 0, "{name}: {section}");
        // an anthill counts per hill
        assert_eq!(
            count("random") + count("mapped"),
            placed,
            "{name}: {section}"
        );
    }
    assert!(
        section["wood_piles"]["random"].as_u64().unwrap() > 0,
        "{section}"
    );
    assert_eq!(section["hunting_stand"]["mapped"], 1);
    assert_eq!(
        section["feed_shack"]["mapped"].as_u64().unwrap()
            + section["feed_rack"]["mapped"].as_u64().unwrap(),
        1
    );
}

#[test]
fn the_addons_and_models_of_the_placed_objects_are_in_the_world() {
    let map = Map::new(ALL);
    map.env
        .replace_proton(
            r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
for d in naves/worlds/*/; do w="$(basename "$d")"; printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"; done
{ for m in misc_deerstand misc_woodpile forest_anthill; do
    if [ -n "$(find "$(pwd -P)/dz" -iname "$m*.p3d" 2>/dev/null)" ]; then echo "$m on P: yes"; else echo "$m on P: no"; fi
  done
  if [ -d "$(pwd -P)/dz/structures/roads/Parts" ]; then echo "Road 2 dirs: 4"; else echo "Road 2 dirs: 0"; fi
} > "$sandbox/binarize.log"
exit 0"#,
        )
        .unwrap();
    // a track is a road of the world: the road archive the fake server has is enough for it
    map.build(on());
    let log = std::fs::read_to_string(map.proj.join("build/logs/binarize.log")).unwrap();
    for model in ["misc_deerstand", "misc_woodpile", "forest_anthill"] {
        assert!(log.contains(&format!("{model} on P: yes")), "{log}");
    }
    let config = map.config();
    for (_, _, addon) in ARCHIVES {
        let addon = addon.to_ascii_lowercase();
        assert!(config.contains(&format!("\"{addon}\"")), "{config}");
    }
    map.build(off());
    for (_, _, addon) in ARCHIVES {
        let config = map.config().to_ascii_lowercase();
        assert!(!config.contains(&addon.to_ascii_lowercase()), "{config}");
    }
}

#[test]
fn a_model_of_another_size_is_an_error() {
    let map = Map::new(ALL);
    write_models(&map.env, Some((ObjectKind::Stand, 0.2)));
    let error = build_with(&map.proj, &map.env.tools(), on(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(error.contains("misc_deerstand"), "{error}");
    // both sizes: the installed one and the one of the table
    assert!(error.contains("2.77") && error.contains("2.57"), "{error}");
    assert!(!map.proj.join("build/staging").exists());
}

#[test]
fn the_check_allows_5_cm_and_looks_at_used_models_only() {
    let map = Map::new(ALL);
    let client = map.env.steam.join("steamapps/common/DayZ");
    let files = || GameFiles::open(&client, &[]).unwrap().0;
    let used: BTreeSet<String> = FOREST_MODELS.iter().map(|m| m.path.to_string()).collect();
    write_models(&map.env, Some((ObjectKind::Shack, 0.04)));
    check_forest_models(&files(), &used).unwrap();
    write_models(&map.env, Some((ObjectKind::Shack, 0.07)));
    let error = check_forest_models(&files(), &used).unwrap_err();
    assert!(error.to_string().contains("misc_feedshack"), "{error}");
    let others: BTreeSet<String> = used
        .iter()
        .filter(|p| !p.contains("feedshack"))
        .cloned()
        .collect();
    check_forest_models(&files(), &others).unwrap();
    // not of the table
    check_forest_models(&files(), &BTreeSet::from([ROCK.to_string()])).unwrap();
}

#[test]
fn two_builds_are_equal() {
    let map = Map::new(ALL);
    let read = |map: &Map| {
        let mission = map.build(on());
        (
            map.staged("test.wrp"),
            map.config(),
            map.report(),
            std::fs::read_to_string(mission.join("mapgrouppos.xml")).ok(),
        )
    };
    let first = read(&map);
    assert_eq!(first, read(&map));
}

#[test]
fn a_stand_has_a_loot_group_at_its_written_position() {
    let map = Map::new(ALL);
    write_proto(&map);
    let groups = |map: &Map| -> Vec<String> {
        let mission = map.build(on());
        std::fs::read_to_string(mission.join("mapgrouppos.xml"))
            .unwrap()
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("<group "))
            .map(str::to_string)
            .collect()
    };
    let pos = |w: &WorldObject| {
        format!(
            "pos=\"{:.6} {:.6} {:.6}\"",
            w.transform[9], w.transform[10], w.transform[11]
        )
    };
    let written = groups(&map);
    let world = map.world();
    let with_loot = |part: &str| -> Vec<&WorldObject> {
        world.iter().filter(|o| o.model.contains(part)).collect()
    };
    let stands = with_loot("misc_deerstand");
    let shacks = with_loot("misc_feedshack");
    assert!(!stands.is_empty() && !shacks.is_empty());
    assert_eq!(written.len(), stands.len() + shacks.len(), "{written:?}");
    for object in stands.iter().chain(&shacks) {
        assert!(
            written.iter().any(|g| g.contains(&pos(object))),
            "{object:?}"
        );
    }
    assert_ne!(with_loot("beetletrap").len(), 0);
    for trap in with_loot("beetletrap") {
        assert!(written.iter().all(|g| !g.contains(&pos(trap))), "{trap:?}");
    }
    // a deleted stand has none
    let stand = stand_of_map(&map.generate(on()));
    edit(&map, &stand, ObjectAction::Deleted);
    assert_eq!(groups(&map).len(), written.len() - 1);
}
