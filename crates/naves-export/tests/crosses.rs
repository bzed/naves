// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The crosses stage in the build (issue #140): the summits' crosses, the wayside crosses and the shrines of a
//! synthetic map, in the world file and in the config, with the models of the game faked; and with the stage off, the
//! world as it is without it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod common;
mod crosses_fake;
mod osm_map;
mod pbo_pack;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::pbf_tagged;
use crosses_fake::write_cross_models;
use naves_core::crosses::{CROSS_MODELS, CROSS_PRESET, CROSSES_ENABLED, SUMMIT_CROSS};
use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::PlacedObject;
use naves_core::project::Project;
use naves_export::build::build_with;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::testing::FakeEnv;
use naves_formats::wrp8::{EditableWorld, WorldObject};
use osm_map::{CENTRE, MAP_M, dem_of, lat_of, lon_of};

/// The lowest ground of the DEM.
const LOW_M: f32 = 500.0;

/// A ridge from north to south, `rise_m` over the map and `half_px` pixel columns from its top to its foot: high
/// enough over the ring of 300 m around its top to be a prominent summit.
fn dem(rise_m: f32, half_px: f32) -> Vec<u8> {
    // the top of the ridge is at x = 250 m; a pixel is about 3.755 m wide and the first one is at x = -626 m
    let top = 233.0;
    dem_of(move |c| {
        let away = (f32::from(u16::try_from(c).unwrap_or_default()) - top).abs();
        LOW_M + (rise_m * (1.0 - away / half_px)).max(0.0)
    })
}

/// The tags of one node.
type Tags = Vec<(&'static str, &'static str)>;
/// A node of the fixture: its id, its place in degrees and its tags.
type Node = (i64, f64, f64, Tags);
/// The places of the fixture's nodes, and their tags.
type Fixture = (Vec<(i64, f64, f64)>, Vec<(i64, Tags)>);

/// The nodes of the map: the prominent summit (101), one that says there is no cross on it (102), one that says
/// nothing on flat ground (103), a cross point beside 102 (104), a wayside cross (105) and a shrine (106). With
/// `crosses` off the map has only 103, which is no summit that gets a cross of its own, and no tags.
fn nodes(crosses: bool) -> Fixture {
    let all: Vec<Node> = vec![
        (
            101,
            lat_of(300.0),
            lon_of(250.0),
            vec![
                ("natural", "peak"),
                ("name", "Hochkreuz"),
                ("summit:cross", "yes"),
            ],
        ),
        (
            102,
            lat_of(600.0),
            lon_of(700.0),
            vec![
                ("natural", "peak"),
                ("name", "Ohnekreuz"),
                ("summit:cross", "no"),
            ],
        ),
        (
            103,
            lat_of(100.0),
            lon_of(100.0),
            vec![("natural", "peak"), ("name", "Flachgipfel")],
        ),
        (
            104,
            lat_of(620.0),
            lon_of(740.0),
            vec![("man_made", "cross")],
        ),
        (
            105,
            lat_of(880.0),
            lon_of(200.0),
            vec![("historic", "wayside_cross")],
        ),
        (
            106,
            lat_of(880.0),
            lon_of(500.0),
            vec![("historic", "wayside_shrine")],
        ),
    ];
    let mut places: Vec<(i64, f64, f64)> = Vec::new();
    let mut tags: Vec<(i64, Tags)> = Vec::new();
    for (id, lat, lon, own) in all {
        if !crosses && id != 103 {
            continue;
        }
        places.push((id, lat, lon));
        if crosses {
            tags.push((id, own));
        }
    }
    (places, tags)
}

/// The map of the fixture: a ridge with summits of the tags above, as `nodes` says.
fn project(proj: &Path, crosses: bool) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/ridge.tif"), dem(200.0, 150.0)).unwrap();
    let (places, tags) = nodes(crosses);
    std::fs::write(
        proj.join("osm/map.osm.pbf"),
        pbf_tagged(&places, &tags, &[]),
    )
    .unwrap();
    let mut p = Project::new("Crosses", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/ridge.tif".into()];
    p.sources.osm = vec!["osm/map.osm.pbf".into()];
    // the stones at the feet need the rock stage, which this map has not
    p.rocks.density = 0.0;
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    p
}

struct Map {
    _dir: tempfile::TempDir,
    env: FakeEnv,
    proj: PathBuf,
}

impl Map {
    fn new(crosses: bool) -> Map {
        let dir = tempfile::tempdir().unwrap();
        let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        project(&proj, crosses);
        write_cross_models(&env, 0.0, &[]);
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

    fn generate_of(&self, project: &Project, stages: Stages) -> Generated {
        generate_with(&self.proj, project, &self.env.tools(), stages, &|_| {}).unwrap()
    }

    fn build(&self, stages: Stages) -> PathBuf {
        build_with(&self.proj, &self.env.tools(), stages, &|_| {})
            .unwrap()
            .mission_dir
    }

    fn staged(&self, name: &str) -> Vec<u8> {
        std::fs::read(
            self.proj
                .join("build/staging/P/naves/worlds/crosses")
                .join(name),
        )
        .unwrap()
    }

    fn world(&self) -> Vec<WorldObject> {
        EditableWorld::read(&mut &self.staged("crosses.wrp")[..])
            .unwrap()
            .objects
    }

    fn report(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.proj.join("build/report.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

fn on() -> Stages {
    Stages {
        crosses: true,
        ..Stages::NO_PLANTS
    }
}

fn off() -> Stages {
    Stages {
        crosses: false,
        ..on()
    }
}

/// Every file of the build, by its name.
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

/// What the maps of the world are, in their order.
fn models(world: &[WorldObject]) -> Vec<String> {
    world.iter().map(|o| o.model.clone()).collect()
}

#[test]
fn the_default_follows_the_constant() {
    assert_eq!(Stages::DEFAULT.crosses, CROSSES_ENABLED);
    const { assert!(CROSSES_ENABLED, "the crosses stage is on") };
    // the tests of the other stages build with it on: a map without cross tags builds as before (see below)
    const { assert!(Stages::NO_PLANTS.crosses) };
}

#[test]
fn a_map_without_crosses_builds_as_without_the_stage() {
    // a map without a peak, a cross point, a wayside cross or a shrine is the build of today, byte for byte
    let map = Map::new(false);
    let built = |stages: Stages| {
        let mission = map.build(stages);
        (
            map.staged("crosses.wrp"),
            map.staged("config.cpp"),
            files_below(&mission),
            map.report(),
        )
    };
    let with = built(on());
    let without = built(off());
    assert!(with.3.get("crosses").is_none());
    assert_eq!(with.3, without.3);
    assert_eq!(with.1, without.1);
    assert_eq!(with.2, without.2);
    assert!(with.0 == without.0, "the world differs");
}

#[test]
fn the_crosses_of_the_map_are_in_the_world_and_the_config() {
    let map = Map::new(true);
    let generated = map.generate(on());
    let crosses = &generated.crosses.objects;
    assert_eq!(crosses.len(), 4, "{crosses:?}");
    for cross in crosses {
        let id = cross.id.clone().unwrap();
        assert_eq!(id.preset, CROSS_PRESET);
        assert!(id.feature.starts_with("node/"), "{id}");
    }
    // the summit cross that says so stands on the prominent summit, scaled to its size; the others are at scale 1
    let summit = crosses
        .iter()
        .find(|c| feature_of(c) == "node/101")
        .unwrap();
    assert_eq!(summit.model, SUMMIT_CROSS.path);
    assert!((2.0..=4.5).contains(&cross_height(&summit.model, summit.scale)));
    let point = crosses
        .iter()
        .find(|c| feature_of(c) == "node/104")
        .unwrap();
    assert_eq!(point.model, SUMMIT_CROSS.path);
    for wayside in ["node/105", "node/106"] {
        let shrine = crosses.iter().find(|c| feature_of(c) == wayside).unwrap();
        assert!((shrine.scale - 1.0).abs() < 1e-9, "{shrine:?}");
        assert_ne!(shrine.model, SUMMIT_CROSS.path);
    }
    map.build(on());
    let world = map.world();
    let start = generated.objects.len();
    let built = &world[start..start + crosses.len()];
    assert_eq!(models(built), models_of(crosses));
    // the config requires the archives of the crosses
    let config = String::from_utf8_lossy(&map.staged("config.cpp")).to_lowercase();
    assert!(config.contains("\"dz_structures\""), "{config}");
    assert!(config.contains("\"dz_structures_bliss\""), "{config}");
    // the report counts them
    let section = &map.report()["crosses"];
    assert_eq!(section["summit_shown"], 2, "{section}");
    assert_eq!(section["summit_assumed"], 0, "{section}");
    assert_eq!(section["wayside_cross"], 1, "{section}");
    assert_eq!(section["wayside_shrine"], 1, "{section}");
    assert_eq!(section["left_out"], 0, "{section}");
    assert_eq!(section["stones"], 0, "{section}");
}

/// The OpenStreetMap element of a cross.
fn feature_of(cross: &PlacedObject) -> &str {
    &cross.id.as_ref().unwrap().feature
}

/// The models of the crosses, in their order.
fn models_of(crosses: &[PlacedObject]) -> Vec<String> {
    crosses.iter().map(|c| c.model.clone()).collect()
}

/// How high the model `model` stands at `scale`, by the table of the crosses.
fn cross_height(model: &str, scale: f64) -> f64 {
    naves_core::crosses::cross_model(model).unwrap().height() * scale
}

#[test]
fn the_project_can_turn_the_crosses_off() {
    let map = Map::new(true);
    let build = |stages: Stages| {
        let project = map.load();
        let generated = map.generate_of(&project, stages);
        let mission = build_with(&map.proj, &map.env.tools(), stages, &|_| {})
            .unwrap()
            .mission_dir;
        (
            generated,
            map.staged("crosses.wrp"),
            map.staged("config.cpp"),
            files_below(&mission),
            map.report(),
        )
    };
    // the stage off, and the stage on with `[crosses] build = false` in the file: one build, byte for byte
    let stage_off = build(off());
    let mut project = map.load();
    project.crosses.build = false;
    project.save(&map.proj).unwrap();
    let off_in_file = build(on());
    assert_eq!(off_in_file.1, stage_off.1);
    assert_eq!(off_in_file.2, stage_off.2);
    assert_eq!(off_in_file.3, stage_off.3);
    assert_eq!(off_in_file.4, stage_off.4);
    assert_eq!(off_in_file.0.crosses.objects, []);
    assert!(off_in_file.0.cross_report.is_none());
    assert!(off_in_file.4.get("crosses").is_none());
    // with the stage on the build is another one
    project.crosses.build = true;
    project.save(&map.proj).unwrap();
    let with_crosses = build(on());
    assert_ne!(with_crosses.0.crosses.objects, []);
    assert!(with_crosses.4.get("crosses").is_some());
    assert!(with_crosses.1 != stage_off.1 || with_crosses.4 != stage_off.4);
}

#[test]
fn without_the_model_no_cross_of_that_kind_is_built_and_the_build_says_so_once() {
    let map = Map::new(true);
    // the straight cross of the summits is not in the install
    write_cross_models(&map.env, 0.0, &[SUMMIT_CROSS.path]);
    let generated = map.generate(on());
    assert!(
        generated
            .crosses
            .objects
            .iter()
            .all(|c| c.model != SUMMIT_CROSS.path)
    );
    assert_eq!(
        generated.crosses.objects.len(),
        2,
        "the wayside crosses stand"
    );
    let warning = generated
        .warnings
        .iter()
        .filter(|w| w.contains(SUMMIT_CROSS.path))
        .count();
    assert_eq!(warning, 1, "{:?}", generated.warnings);
    assert!(
        generated
            .warnings
            .iter()
            .any(|w| w.starts_with("no summit crosses are built:")),
        "{:?}",
        generated.warnings
    );
    let report = generated.cross_report.unwrap();
    assert_eq!(report.summit_shown, 0);
    assert_eq!(report.wayside_cross, 1);
    // with the stage off the install is not asked
    let quiet = map.generate(off());
    assert!(
        quiet
            .warnings
            .iter()
            .all(|w| !w.contains(SUMMIT_CROSS.path))
    );
}

#[test]
fn a_cross_model_of_another_size_is_an_error() {
    let map = Map::new(true);
    // a game update that changed the size of a model leaves the build standing it on the table's numbers: it is an
    // error, as for the rocks and the forest objects
    write_cross_models(&map.env, 0.2, &[]);
    let error = build_with(&map.proj, &map.env.tools(), on(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(
        CROSS_MODELS.iter().any(|m| error.contains(m.path)),
        "{error}"
    );
    assert!(!map.proj.join("build/staging").exists());
    // the stage off, the models are not looked at
    map.build(off());
}

#[test]
fn two_builds_are_equal() {
    let map = Map::new(true);
    let read = |map: &Map| {
        let mission = map.build(on());
        (
            map.staged("crosses.wrp"),
            map.staged("config.cpp"),
            map.report(),
            files_below(&mission),
        )
    };
    let first = read(&map);
    assert_eq!(first, read(&map));
}

/// Writes the user's edit `action` of the cross `object`.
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

fn geo(map: &Map, x: f64, y: f64) -> (f64, f64) {
    MapGeo::new(&map.load()).unwrap().to_geo(x, y).unwrap()
}

/// The cross of the summit that says it has one.
fn summit_cross(generated: &Generated) -> PlacedObject {
    (generated.crosses.objects.iter())
        .find(|c| feature_of(c) == "node/101")
        .unwrap()
        .clone()
}

fn moved(map: &Map, cross: &PlacedObject) -> ObjectAction {
    ObjectAction::Moved {
        at: geo(map, cross.x + 50.0, cross.y),
        yaw_deg: 0.0,
    }
}

#[test]
fn a_moved_cross_stays_when_the_data_has_no_cross_any_more() {
    let map = Map::new(true);
    let cross = summit_cross(&map.generate(on()));
    edit(&map, &cross, moved(&map, &cross));
    // the next import has no peak, no cross and no shrine
    let fresh = project(&map.proj, false);
    naves_export::osm_import::import(&map.proj, &fresh, true).unwrap();
    let generated = map.generate(on());
    let crosses = &generated.crosses.objects;
    assert_eq!(crosses.len(), 1, "{crosses:?}");
    assert_eq!(crosses[0].id, cross.id);
    assert!((crosses[0].x - cross.x - 50.0).abs() < 0.1, "{crosses:?}");
    assert!(
        (generated.warnings.iter()).any(|w| w.contains("node/101")),
        "{:?}",
        generated.warnings
    );
}

#[test]
fn an_edit_that_needs_a_missing_model_waits() {
    let map = Map::new(true);
    let built = map.generate(on());
    let cross = summit_cross(&built);
    edit(&map, &cross, moved(&map, &cross));
    write_cross_models(&map.env, 0.0, &[SUMMIT_CROSS.path]);
    let generated = map.generate(on());
    assert!(
        (generated.crosses.objects.iter()).all(|c| c.model != SUMMIT_CROSS.path),
        "{:?}",
        generated.crosses.objects
    );
    let warning = "1 edit(s) of crosses wait until their models are installed";
    assert!(
        generated.warnings.iter().any(|w| w == warning),
        "{:?}",
        generated.warnings
    );
    map.build(on());
}

#[test]
fn a_model_that_only_the_server_has_is_left_out() {
    let map = Map::new(true);
    let server = map.env.server.join("addons/structures.pbo");
    let whole = std::fs::read(&server).unwrap();
    write_cross_models(&map.env, 0.0, &[SUMMIT_CROSS.path]);
    std::fs::write(&server, whole).unwrap();
    // the build takes the models from the client
    map.build(on());
    assert_eq!(map.report()["crosses"]["summit_shown"], 0);
}

#[test]
fn a_rock_in_the_place_of_a_cross_is_checked_like_the_rocks() {
    let map = Map::new(true);
    let cross = summit_cross(&map.generate(on()));
    let stone = naves_core::rocks::STONE_MODELS[0].path;
    edit(
        &map,
        &cross,
        ObjectAction::Replaced {
            model: stone.to_owned(),
        },
    );
    // this install does not have it
    let error = build_with(&map.proj, &map.env.tools(), on(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(error.contains(stone), "{error}");
}
