// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The power line stage in the build: poles and wires of a `minor_line` on a synthetic map, with the game's models
//! faked, and with the stage off the world as it is without it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod kept;
mod osm_map;
mod pbo_pack;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::edits::{
    By, Earthwork, ElementId, HeightMode, NewBridge, NewModel, NewObjectEdit, ObjectAction,
    ObjectEdits, WayAction, WayEdit, WayEdits,
};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{ObjectId, PlacedObject, piece_transform};
use naves_core::power::models::{HV_TOWER, pole_model};
use naves_core::power::wires::{WIRE, WIRE_MAIN};
use naves_core::project::Project;
use naves_core::validate::Rule;
use naves_core::vegetation::tags::{SHIPPED_TAGS, read_tags};
use naves_export::build::build_with;
use naves_export::catalog_read::check_power_models;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::testing::{FakeEnv, SYNTHETIC_CENTRE};
use naves_formats::odol::synthetic::model_bytes;
use naves_formats::wrp8::{EditableWorld, WorldObject};
use osm_map::{CENTRE, FLAT_M, MAP_M, dem, dem_of, lat_of, lon_of, pbf};

const ARCHIVE: &str = "addons/structures_industrial_bliss.pbo";
const ADDON: &str = "DZ_Structures_Bliss_Industrial";
const TOWER_ARCHIVE: &str = "addons/structures_industrial.pbo";
const TOWER_ADDON: &str = "DZ_Structures_Industrial";
const PREFIX: &str = "DZ\\structures_bliss\\industrial";
const TOWER_PREFIX: &str = "DZ\\structures\\industrial";
const WOOD5: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d";
const WOOD5_END: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_end.p3d";
const WOOD5_J: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_j.p3d";
const WOOD4_A: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood4_a.p3d";

/// What the OpenStreetMap data of a test map has.
#[derive(Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "switches of a test map")]
struct Opts {
    road: bool,
    /// A `minor_line` of three poles with a bend, at 600 m north.
    line: bool,
    osm: bool,
    /// A forest over the west half of the line.
    forest: bool,
    /// A `minor_line` of four poles from south to north that crosses the road at 500 m east.
    crossing: bool,
    /// A `line` of three towers some 80 m apart with a bend, at 700 m north.
    towers: bool,
}

const ALL: Opts = Opts {
    road: true,
    line: true,
    osm: true,
    forest: false,
    crossing: false,
    towers: false,
};

fn project(proj: &Path, opts: Opts) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/flat.tif"), dem(0.0, FLAT_M)).unwrap();
    let mut nodes = Vec::new();
    let mut ways = Vec::new();
    let mut put = |id: i64, x: f64, y: f64| nodes.push((id, lat_of(y), lon_of(x)));
    if opts.road {
        put(50, 100.0, 300.0);
        put(51, 900.0, 300.0);
        ways.push((10, vec![50, 51], vec![("highway", "service")]));
    }
    if opts.line {
        put(400, 200.0, 600.0);
        put(401, 260.0, 600.0);
        put(402, 320.0, 630.0);
        ways.push((40, vec![400, 401, 402], vec![("power", "minor_line")]));
    }
    if opts.crossing {
        for (id, y) in [(500, 240.0), (501, 280.0), (502, 320.0), (503, 360.0)] {
            put(id, 500.0, y);
        }
        ways.push((41, vec![500, 501, 502, 503], vec![("power", "minor_line")]));
    }
    if opts.towers {
        for (id, x, y) in [
            (600, 300.0, 700.0),
            (601, 380.0, 700.0),
            (602, 460.0, 730.0),
        ] {
            put(id, x, y);
        }
        ways.push((42, vec![600, 601, 602], vec![("power", "line")]));
    }
    if opts.forest {
        for (id, x, y) in [
            (200, 100.0, 450.0),
            (201, 500.0, 450.0),
            (202, 500.0, 800.0),
            (203, 100.0, 800.0),
        ] {
            put(id, x, y);
        }
        ways.push((
            60,
            vec![200, 201, 202, 203, 200],
            vec![("landuse", "forest")],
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

/// A model with a bounding box of `half` metres to either side of its middle (x, up, z).
fn model_of([x, y, z]: [f64; 3]) -> Vec<u8> {
    let mut bytes = model_bytes(&[("x", [0.0; 3])]);
    let lods = usize::try_from(u32::from_le_bytes(
        bytes.get(8..12).unwrap().try_into().unwrap(),
    ))
    .unwrap();
    let at = 12 + 4 * lods + 48;
    #[expect(clippy::cast_possible_truncation, reason = "small test sizes")]
    let bbox = [-x, -y, -z, x, y, z].map(|v| v as f32);
    for (i, v) in bbox.iter().enumerate() {
        bytes
            .get_mut(at + 4 * i..at + 4 * i + 4)
            .unwrap()
            .copy_from_slice(&v.to_le_bytes());
    }
    // the centre follows the two boxes; off the author's zero, as the poles of the game have it
    let centre = at + 48;
    for (i, v) in SYNTHETIC_CENTRE.iter().enumerate() {
        bytes
            .get_mut(centre + 4 * i..centre + 4 * i + 4)
            .unwrap()
            .copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

/// The half bounding boxes of the pole models as measured in the game: across the crossbar (x), up and along the
/// line (z), which the lower arm of the joint widens.
fn sizes() -> Vec<(&'static str, [f64; 3])> {
    vec![
        (WOOD5, [1.505, 4.608, 0.197]),
        (WOOD5_END, [1.505, 4.608, 0.634]),
        (WOOD5_J, [1.506, 4.608, 1.226]),
        (WOOD4_A, [1.520, 5.462, 0.203]),
    ]
}

/// The pole archive at `rel` below the fake server with a model for each of `models`.
fn write_poles(server: &Path, rel: &str, models: &[(&str, [f64; 3])]) {
    // the archive of the game holds the wire pieces too
    let mut all = models.to_vec();
    all.push((WIRE, [0.05, 0.4, 25.0]));
    all.push((WIRE_MAIN, [0.05, 0.4, 25.0]));
    write_archive(server, rel, PREFIX, &all);
}

/// The tower in its archive.
fn write_tower(server: &Path, half: [f64; 3]) {
    write_archive(
        server,
        TOWER_ARCHIVE,
        TOWER_PREFIX,
        &[(HV_TOWER.path, half)],
    );
}

fn write_archive(server: &Path, rel: &str, prefix: &str, models: &[(&str, [f64; 3])]) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), prefix).unwrap();
    std::fs::create_dir_all(tree.path().join("Power")).unwrap();
    for (path, half) in models {
        let name = path.rsplit('\\').next().unwrap();
        std::fs::write(tree.path().join("Power").join(name), model_of(*half)).unwrap();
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

struct Map {
    _dir: tempfile::TempDir,
    env: FakeEnv,
    proj: PathBuf,
}

impl Map {
    /// The fake tools and the project, without the pole archive.
    fn bare(opts: Opts) -> Map {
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

    fn new(opts: Opts) -> Map {
        let map = Map::bare(opts);
        write_poles(&map.env.server, ARCHIVE, &sizes());
        write_tower(&map.env.server, HV_TOWER.half_box_m);
        map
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

fn on() -> Stages {
    Stages {
        power: true,
        ..Stages::default()
    }
}

fn off() -> Stages {
    Stages {
        power: false,
        ..Stages::default()
    }
}

fn poles(generated: &Generated) -> Vec<(&PlacedObject, f32)> {
    generated
        .objects
        .iter()
        .zip(generated.heights.iter().copied())
        .filter(|(o, _)| o.id.as_ref().is_some_and(|id| id.preset == "power"))
        .collect()
}

fn id_of(node: i64) -> ObjectId {
    format!("power/node/{node}/0").parse().unwrap()
}

/// The latitude and longitude of a place in map metres, by the projection of the map.
fn geo(map: &Map, x: f64, y: f64) -> (f64, f64) {
    MapGeo::new(&Project::load(&map.proj).unwrap())
        .unwrap()
        .to_geo(x, y)
        .unwrap()
}

/// Writes an edit of the pole of `node` to `edits/objects.toml`, pinned to the pole as `built` has it.
fn edit(map: &Map, built: &Generated, node: i64, action: ObjectAction) {
    let id = id_of(node);
    let (pole, _) = poles(built)
        .into_iter()
        .find(|(o, _)| o.id.as_ref() == Some(&id))
        .unwrap();
    let mut edits = ObjectEdits::load(&map.proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: id,
            generated_model: pole.model.clone(),
            generated_at: geo(map, pole.x, pole.y),
            generated_yaw_deg: pole.yaw.to_degrees(),
            edit: action,
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
}

#[test]
fn switched_off_the_world_is_unchanged() {
    assert!(!Stages::default().power);
    let with = Map::bare(ALL);
    let without = Map::bare(Opts { line: false, ..ALL });
    // a tower the user places by hand is an object like any other while the stage is off
    for map in [&with, &without] {
        write_tower(&map.env.server, HV_TOWER.half_box_m);
        let mut edits = ObjectEdits::default();
        edits
            .add_model(NewModel {
                model: HV_TOWER.path.to_string(),
                at: geo(map, 494.0, 270.0),
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                roll_deg: 0.0,
                scale: 1.0,
                height: HeightMode::Ground,
                earthwork: None,
                by: By::User,
            })
            .unwrap();
        edits.save(&map.proj).unwrap();
    }
    with.build(Stages::default());
    without.build(Stages::default());
    assert_eq!(with.staged("test.wrp"), without.staged("test.wrp"));
    assert_eq!(with.config(), without.config());
    assert!(!with.config().contains(TOWER_ADDON), "{}", with.config());
    assert!(with.report().get("power").is_none());
    let generated = with.generate(Stages::default());
    assert_eq!(generated.wires.len(), 0);
    assert!(generated.power_report.is_none());
    assert_eq!(poles(&generated).len(), 0);
}

/// With the vegetation on, its surroundings and fills are code shared with the power stage. With that stage off, the
/// edits of poles change nothing: one that ran would move the strip of the line with the moved pole.
#[test]
fn switched_off_pole_edits_leave_the_vegetation_unchanged() {
    let map = Map::new(Opts {
        forest: true,
        ..ALL
    });
    write_plants(&map.env.server);
    let vegetation = Stages {
        vegetation: true,
        ..off()
    };
    let built = map.generate(Stages {
        vegetation: true,
        ..on()
    });
    let result = |map: &Map| {
        map.build(vegetation);
        (map.world(), map.config())
    };
    let without = result(&map);
    assert!(without.0.iter().any(|o| o.model.contains("\\t_")));
    edit(
        &map,
        &built,
        401,
        ObjectAction::Moved {
            at: geo(&map, 260.0, 640.0),
            yaw_deg: 30.0,
        },
    );
    edit(&map, &built, 400, ObjectAction::Deleted);
    let with = result(&map);
    assert_eq!(with.0.len(), without.0.len());
    for (a, b) in with.0.iter().zip(&without.0) {
        assert_eq!((&a.model, a.transform), (&b.model, b.transform));
    }
    assert_eq!(with.1, without.1);
    let generated = map.generate(vegetation);
    assert_eq!(generated.wires.len(), 0);
    assert_eq!(poles(&generated).len(), 0);
}

/// Without a line the power stage adds nothing to the shared code: the crowns and the strips are as without it.
#[test]
fn a_map_without_lines_has_the_same_forest_with_the_stage_on_and_off() {
    let map = Map::bare(Opts {
        line: false,
        forest: true,
        ..ALL
    });
    write_plants(&map.env.server);
    let result = |power: bool| {
        map.build(Stages {
            vegetation: true,
            power,
            ..Stages::default()
        });
        (map.staged("test.wrp"), map.config())
    };
    let without = result(false);
    assert!(map.world().iter().any(|o| o.model.contains("\\t_")));
    assert_eq!(without, result(true));
}

#[test]
fn poles_and_wires_reach_the_world() {
    let map = Map::new(ALL);
    map.build(on());
    let generated = map.generate(on());
    let built = poles(&generated);
    assert_eq!(built.len(), 3, "{built:?}");
    for (pole, height) in &built {
        assert!(pole_model(&pole.model).is_some(), "{pole:?}");
        assert!((pole.scale - 1.0).abs() < 1e-12);
        // the middle of the model: half its height over the flat ground
        assert!((height - (FLAT_M + 4.61)).abs() < 0.01, "{height}");
    }
    assert_eq!(
        built.iter().filter(|(p, _)| p.model == WOOD5_END).count(),
        2
    );
    assert_eq!(generated.wires.len(), 6);
    assert_eq!(generated.footprints.len(), generated.objects.len());

    let world = map.world();
    assert_eq!(world.len(), generated.objects.len() + 6);
    let records = |part: &str| world.iter().filter(|o| o.model.contains(part)).count();
    assert_eq!(records("power_pole_"), 3);
    assert_eq!(records("power_wire_50"), 6);
    assert_eq!(records("power_wire_50_main"), 2);
    // the wires come after everything else, each with its own transform, and are numbered on
    let wires = world.get(generated.objects.len()..).unwrap();
    for (record, wire) in wires.iter().zip(&generated.wires) {
        assert_eq!(record.model, wire.model);
        assert_eq!(record.transform, wire.transform);
    }
    for (i, record) in world.iter().enumerate() {
        assert_eq!(record.id, i32::try_from(i + 1).unwrap());
    }

    let report = map.report();
    let power = report.get("power").expect("a power section");
    assert_eq!(power["poles"], 3);
    assert_eq!(power["wires"], 6);
    assert_eq!(power["spans_without_wires"], 0);
    assert!(power["length_m"].as_f64().unwrap() > 120.0, "{power}");
}

#[test]
fn binarize_gets_the_pole_models_on_its_drive() {
    let map = Map::new(ALL);
    map.env
        .replace_proton(
            r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
for d in "$(pwd -P)"/naves/worlds/*/; do
  w="$(basename "$d")"
  printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"
done
{ echo "fake binarize log"
  if [ -n "$(find "$(pwd -P)/dz/structures_bliss/industrial" -iname 'power_pole_wood5.p3d' 2>/dev/null)" ]; then echo "pole models on P: yes"; else echo "pole models on P: no"; fi
  if [ -d "$(pwd -P)/dz/structures/roads/Parts" ]; then echo "Road 2 dirs: 4"; else echo "Road 2 dirs: 0"; fi
} > "$sandbox/binarize.log"
exit 0"#,
        )
        .unwrap();
    map.build(on());
    let log = std::fs::read_to_string(map.proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("pole models on P: yes"), "{log}");
    assert!(!map.proj.join("build/staging/P/dz").exists());
}

#[test]
fn the_addon_is_required_with_poles_only() {
    let map = Map::new(Opts { road: false, ..ALL });
    // no road: the poles do not make a world with roads
    map.build(on());
    let config = map.config();
    assert!(config.contains(&format!("\"{ADDON}\"")), "{config}");
    assert!(!config.contains("DZ_Structures_Roads"), "{config}");
    map.build(off());
    assert!(!map.config().contains(ADDON));
}

#[test]
fn a_map_without_lines_needs_no_archive() {
    for opts in [
        Opts { line: false, ..ALL },
        Opts {
            road: false,
            line: false,
            osm: false,
            forest: false,
            crossing: false,
            towers: false,
        },
    ] {
        let map = Map::bare(opts);
        assert!(!map.env.server.join(ARCHIVE).exists());
        map.build(on());
        assert!(!map.config().contains(ADDON));
        let report = map.report();
        let power = report.get("power").expect("a power section");
        for key in [
            "poles",
            "added",
            "moved",
            "dropped",
            "wires",
            "spans_without_wires",
            "interruptions",
        ] {
            assert_eq!(power[key], 0, "{key}: {power}");
        }
        assert_eq!(power["length_m"], 0.0);
    }
}

const LARGE: Opts = Opts {
    road: false,
    line: false,
    towers: true,
    ..ALL
};

/// The rock of these tests, in an archive of the fake client, and its bounding centre.
const ROCK: &str = "dz\\rocks\\rock_big.p3d";
const ROCK_CENTRE: [f32; 3] = [1.0, 4.0, -2.0];

fn write_rock(map: &Map) {
    pbo_pack::pack(
        &map.env.steam.join("steamapps/common/DayZ"),
        "Addons/rocks.pbo",
        "DZ\\rocks",
        &[(
            "rock_big.p3d",
            naves_formats::odol::synthetic::boxed_model_bytes([-1.0; 3], [1.0; 3], ROCK_CENTRE),
        )],
    );
}

#[test]
fn generated_poles_and_towers_keep_their_positions() {
    for opts in [ALL, LARGE] {
        let map = Map::new(opts);
        map.build(on());
        let generated = map.generate(on());
        let seen = kept::assert_kept(&map.proj, &generated, |o| pole_model(&o.model).is_some());
        assert!(!seen.is_empty(), "{:?}", generated.objects);
    }
}

#[test]
fn a_hand_placed_pole_and_a_model_in_place_of_a_pole_stand_on_their_zero() {
    let map = Map::new(ALL);
    write_rock(&map);
    let built = map.generate(on());
    edit(
        &map,
        &built,
        401,
        ObjectAction::Replaced {
            model: ROCK.to_string(),
        },
    );
    let mut edits = ObjectEdits::load(&map.proj).unwrap();
    edits
        .add_model(NewModel {
            model: WOOD5.to_string(),
            at: geo(&map, 600.0, 600.0),
            yaw_deg: 30.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::Ground,
            earthwork: None,
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
    map.build(on());
    let generated = map.generate(on());
    let world = kept::staged(&map.proj);
    for (model, centre) in [(ROCK, ROCK_CENTRE), (WOOD5, SYNTHETIC_CENTRE)] {
        let (i, object) = generated
            .objects
            .iter()
            .enumerate()
            .find(|(_, o)| o.model == model && (model == ROCK || o.id.is_none()))
            .unwrap();
        let ground = generated.heightmap.sample(object.x, object.y).height;
        assert!((generated.heights[i] - ground).abs() < 1e-3, "{model}");
        let expected = kept::to_centre(piece_transform(object, ground), centre);
        assert!(
            kept::same(world[i].1, expected),
            "{model}: {:?}, expected {expected:?}",
            world[i].1
        );
    }
}

#[test]
fn a_pole_replaced_in_a_world_without_roads_needs_no_road_network() {
    let map = Map::new(Opts { road: false, ..ALL });
    write_rock(&map);
    let built = map.generate(on());
    edit(
        &map,
        &built,
        401,
        ObjectAction::Replaced {
            model: ROCK.to_string(),
        },
    );
    map.env
        .replace_proton(
            r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
for d in naves/worlds/*/; do w="$(basename "$d")"; printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"; done
echo "Road 0 dirs: 0" > "$sandbox/binarize.log"
exit 0"#,
        )
        .unwrap();
    map.build(on());
}

#[test]
fn towers_and_wires_reach_the_world() {
    let map = Map::new(LARGE);
    map.build(on());
    let generated = map.generate(on());
    let built = poles(&generated);
    assert_eq!(built.len(), 3, "{built:?}");
    for (tower, height) in &built {
        assert_eq!(tower.model, HV_TOWER.path);
        // the middle of the model: half its height over the flat ground
        assert!((height - (FLAT_M + 9.32)).abs() < 0.01, "{height}");
    }
    // seven wires for each of the two spans, one of each on the map
    let world = map.world();
    let records = |part: &str| world.iter().filter(|o| o.model.contains(part)).count();
    assert_eq!(records("power_hv_tower"), 3);
    assert_eq!(records("power_wire_50"), 14);
    assert_eq!(records("power_wire_50_main"), 2);
    assert_eq!(generated.wires.len(), 14);
    let report = map.report();
    assert_eq!(report["power"]["poles"], 3);
    assert_eq!(report["power"]["wires"], 14);
    assert!(report["power"].get("high_lines_skipped").is_none());
    assert_eq!(
        generated.warnings.iter().find(|w| w.contains("voltage")),
        None
    );
}

#[test]
fn a_tower_put_by_hand_needs_its_addon_however_it_is_spelled() {
    let map = Map::new(ALL);
    let built = map.generate(on());
    let spelled = HV_TOWER.path.replace('\\', "/");
    edit(&map, &built, 401, ObjectAction::Replaced { model: spelled });
    map.build(on());
    let config = map.config();
    assert!(config.contains(&format!("\"{TOWER_ADDON}\"")), "{config}");
}

#[test]
fn only_towers_need_their_archive() {
    // small lines alone need neither the archive nor the addon of the towers
    let map = Map::new(ALL);
    std::fs::remove_file(map.env.server.join(TOWER_ARCHIVE)).unwrap();
    map.build(on());
    let config = map.config();
    assert!(config.contains(&format!("\"{ADDON}\"")), "{config}");
    assert!(!config.contains(&format!("\"{TOWER_ADDON}\"")), "{config}");

    let map = Map::new(LARGE);
    map.build(on());
    let config = map.config();
    // the wires are the bliss addon's
    for addon in [ADDON, TOWER_ADDON] {
        assert!(config.contains(&format!("\"{addon}\"")), "{config}");
    }
    map.build(off());
    assert!(!map.config().contains(TOWER_ADDON));

    std::fs::remove_file(map.env.server.join(TOWER_ARCHIVE)).unwrap();
    let p = Project::load(&map.proj).unwrap();
    let error = generate_with(&map.proj, &p, &map.env.tools(), on(), &|_| {}).unwrap_err();
    assert!(
        error.to_string().contains("structures_industrial.pbo"),
        "{error}"
    );
}

#[test]
fn a_changed_tower_stops_the_build() {
    let map = Map::new(LARGE);
    let mut half = HV_TOWER.half_box_m;
    half[1] += 0.1;
    write_tower(&map.env.server, half);
    let p = Project::load(&map.proj).unwrap();
    let error = generate_with(&map.proj, &p, &map.env.tools(), on(), &|_| {}).unwrap_err();
    assert!(error.to_string().contains("power_hv_tower"), "{error}");
}

#[test]
fn binarize_gets_the_tower_on_its_drive() {
    let map = Map::new(LARGE);
    map.env
        .replace_proton(
            r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
for d in "$(pwd -P)"/naves/worlds/*/; do
  w="$(basename "$d")"
  printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"
done
{ echo "fake binarize log"
  if [ -n "$(find "$(pwd -P)/dz/structures/industrial" -iname 'power_hv_tower.p3d' 2>/dev/null)" ]; then echo "tower on P: yes"; else echo "tower on P: no"; fi
  if [ -n "$(find "$(pwd -P)/dz/structures_bliss/industrial" -iname 'power_pole_wood5.p3d' 2>/dev/null)" ]; then echo "wire archive on P: yes"; else echo "wire archive on P: no"; fi
  if [ -d "$(pwd -P)/dz/structures/roads/Parts" ]; then echo "Road 2 dirs: 4"; else echo "Road 2 dirs: 0"; fi
} > "$sandbox/binarize.log"
exit 0"#,
        )
        .unwrap();
    map.build(on());
    let log = std::fs::read_to_string(map.proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("tower on P: yes"), "{log}");
    assert!(log.contains("wire archive on P: yes"), "{log}");
}

#[test]
fn a_map_with_lines_and_no_archive_says_which() {
    let map = Map::bare(ALL);
    let p = Project::load(&map.proj).unwrap();
    let error = generate_with(&map.proj, &p, &map.env.tools(), on(), &|_| {}).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("structures_industrial_bliss.pbo"),
        "{error}"
    );
}

#[test]
fn a_changed_model_stops_the_build() {
    for (change, expected) in [
        (
            [1.505, 5.0, 0.634],
            "is 10.00 m tall, Náves knows it with 9.22 m",
        ),
        (
            [1.505, 4.608, 0.90],
            "is 1.80 m deep, Náves knows it with 1.27 m",
        ),
    ] {
        let map = Map::bare(ALL);
        let mut models = sizes();
        for (path, half) in &mut models {
            if *path == WOOD5_END {
                *half = change;
            }
        }
        write_poles(&map.env.server, ARCHIVE, &models);
        let p = Project::load(&map.proj).unwrap();
        let error = build_with(&map.proj, &map.env.tools(), on(), &|_| {})
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("the installed model {WOOD5_END}")) && error.contains(expected),
            "{error}"
        );
        assert!(error.contains("its attachment points have to be measured again"));
        assert!(!map.proj.join("build/staging").exists(), "{p:?}");
    }
}

#[test]
fn every_side_of_every_model_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    for (path, size) in sizes() {
        for (axis, measure) in [(0, "wide"), (1, "tall"), (2, "deep")] {
            let mut changed = size;
            *changed.get_mut(axis).unwrap() += 0.1;
            write_poles(dir.path(), ARCHIVE, &[(path, changed)]);
            let used = BTreeSet::from([path.to_string()]);
            let error = check_power_models(dir.path(), &used)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&format!("the installed model {path}"))
                    && error.contains(&format!(" m {measure}, ")),
                "{path} {measure}: {error}"
            );
        }
    }
}

/// A tower is in another archive than the small poles.
#[test]
fn a_tower_is_looked_for_in_its_own_archive() {
    let dir = tempfile::tempdir().unwrap();
    write_poles(dir.path(), ARCHIVE, &sizes());
    let used = BTreeSet::from([WOOD5.to_string(), HV_TOWER.path.to_string()]);
    let error = check_power_models(dir.path(), &used).unwrap_err();
    assert!(
        error.to_string().contains("structures_industrial.pbo"),
        "{error}"
    );
    write_tower(dir.path(), HV_TOWER.half_box_m);
    check_power_models(dir.path(), &used).unwrap();
    check_power_models(dir.path(), &BTreeSet::from([HV_TOWER.path.to_string()])).unwrap();
}

#[test]
fn a_model_within_5_cm_of_the_table_passes() {
    let map = Map::bare(ALL);
    let models: Vec<_> = sizes()
        .into_iter()
        .map(|(path, [x, y, z])| (path, [x + 0.04, y + 0.04, z + 0.04]))
        .collect();
    write_poles(&map.env.server, ARCHIVE, &models);
    assert_eq!(poles(&map.generate(on())).len(), 3);
}

#[test]
fn the_archive_is_found_in_any_case() {
    let map = Map::bare(ALL);
    write_poles(
        &map.env.server,
        "addons/Structures_Industrial_Bliss.PBO",
        &sizes(),
    );
    map.build(on());
    assert!(map.config().contains(ADDON));
}

#[test]
fn two_builds_are_equal() {
    let map = Map::new(ALL);
    let read = |map: &Map| {
        map.build(on());
        (map.staged("test.wrp"), map.config(), map.report())
    };
    let first = read(&map);
    assert_eq!(first.2["power"]["wires"], 6);
    assert_eq!(first, read(&map));
}

#[test]
fn an_edit_waits_while_the_stage_is_off() {
    let map = Map::new(ALL);
    let built = map.generate(on());
    // one edit of each kind: a deletion would otherwise be dropped silently
    edit(
        &map,
        &built,
        401,
        ObjectAction::Moved {
            at: geo(&map, 260.0, 606.0),
            yaw_deg: 30.0,
        },
    );
    edit(&map, &built, 400, ObjectAction::Deleted);
    let file = std::fs::read(map.proj.join("edits/objects.toml")).unwrap();
    let warning = "2 edit(s) of power poles wait until power lines are built";

    let waiting = map.generate(off());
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
    assert!(waiting.objects.iter().all(|o| !o.model.contains("power")));
    assert_eq!(
        std::fs::read(map.proj.join("edits/objects.toml")).unwrap(),
        file
    );

    let applied = map.generate(on());
    assert!(!applied.warnings.iter().any(|w| w == warning));
    assert_eq!(applied.objects_report.edited, 2);
    let standing = poles(&applied);
    assert_eq!(standing.len(), 2, "{standing:?}");
    let (moved, _) = standing
        .iter()
        .find(|(o, _)| o.id == Some(id_of(401)))
        .unwrap();
    assert!((moved.x - 260.0).hypot(moved.y - 606.0) < 0.05, "{moved:?}");
    assert!((moved.yaw.to_degrees() - 30.0).abs() < 1e-6);
    assert_eq!(applied.wires.len(), 3);
}

#[test]
fn a_replaced_pole_stands_on_the_ground_without_wires() {
    let map = Map::new(ALL);
    let built = map.generate(on());
    let rock = "dz\\rocks\\rock_big.p3d".to_string();
    edit(
        &map,
        &built,
        401,
        ObjectAction::Replaced {
            model: rock.clone(),
        },
    );
    let replaced = map.generate(on());
    let standing = poles(&replaced);
    let (pole, height) = standing
        .iter()
        .find(|(o, _)| o.id == Some(id_of(401)))
        .unwrap();
    assert_eq!(pole.model, rock);
    assert!((height - FLAT_M).abs() < 0.01, "{height}");
    assert_eq!(replaced.wires.len(), 0);
}

#[test]
fn an_edit_of_a_pole_that_is_gone_places_nothing_and_says_so() {
    let map = Map::new(ALL);
    let built = map.generate(on());
    edit(
        &map,
        &built,
        401,
        ObjectAction::Moved {
            at: geo(&map, 260.0, 606.0),
            yaw_deg: 0.0,
        },
    );
    let mut edits = ObjectEdits::load(&map.proj).unwrap();
    let entry = edits.objects.first().unwrap().clone();
    edits.reset_object(&entry.object);
    edits
        .set_object_edit(NewObjectEdit {
            object: id_of(999),
            generated_model: WOOD5.to_string(),
            generated_at: entry.generated_at,
            generated_yaw_deg: 0.0,
            edit: entry.edit,
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
    let generated = map.generate(on());
    assert_eq!(poles(&generated).len(), 3);
    assert_eq!(generated.objects.len(), built.objects.len());
    let found: Vec<&str> = generated
        .violations
        .iter()
        .filter(|v| v.rule == Rule::OrphanedEdit)
        .map(|v| v.message.as_str())
        .collect();
    assert_eq!(
        found,
        [
            "The edit of power/node/999/0 matches no power pole that it can change; it is kept in the file and places \
          nothing"
        ]
    );
}

/// `addons/plants.pbo` of the fake server, with a model for every tag of the shipped tag file that lies in it.
fn write_plants(server: &Path) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), "DZ\\plants").unwrap();
    for path in read_tags(SHIPPED_TAGS).unwrap().keys() {
        let Some(inside) = path.strip_prefix("dz\\plants\\") else {
            continue;
        };
        let file = tree.path().join(inside.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, model_of([3.0, 10.0, 3.0])).unwrap();
    }
    let mut warnings = Warnings::new();
    let packed =
        PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings).unwrap();
    let mut bytes = Vec::new();
    packed.write(&mut bytes).unwrap();
    std::fs::create_dir_all(server.join("addons")).unwrap();
    std::fs::write(server.join("addons/plants.pbo"), bytes).unwrap();
}

/// How many trees (bushes stay under a line) stand within `near` metres of the segment from `a` to `b`.
fn trees_near(generated: &Generated, a: (f64, f64), b: (f64, f64), near: f64) -> usize {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    generated
        .vegetation
        .iter()
        .filter(|o| o.model.contains("\\t_"))
        .filter(|o| {
            let t = (((o.x - a.0) * dx + (o.y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (o.x - a.0 - t * dx).hypot(o.y - a.1 - t * dy) < near
        })
        .count()
}

#[test]
fn the_forest_is_kept_off_the_poles_as_built_and_the_wires_come_last() {
    let map = Map::new(Opts {
        forest: true,
        ..ALL
    });
    write_plants(&map.env.server);
    let both = Stages {
        vegetation: true,
        ..on()
    };
    // a pole moved 40 m off its line: the strip goes with it
    let built = map.generate(both);
    let at = |generated: &Generated, node: i64| {
        let found = poles(generated)
            .into_iter()
            .find(|(o, _)| o.id == Some(id_of(node)))
            .unwrap()
            .0
            .clone();
        ((found.x, found.y), found.yaw)
    };
    let (start, _) = at(&built, 400);
    let (old, yaw) = at(&built, 401);
    edit(
        &map,
        &built,
        401,
        ObjectAction::Moved {
            at: geo(&map, old.0, old.1 + 40.0),
            yaw_deg: yaw.to_degrees(),
        },
    );
    let generated = map.generate(both);
    let (moved, _) = at(&generated, 401);
    assert!((moved.1 - old.1 - 40.0).abs() < 0.1, "{old:?} {moved:?}");
    let between =
        |a: (f64, f64), b: (f64, f64), t: f64| (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
    // no crown rule to speak of at 3.5 m: nothing grows within 4 m of the line as it stands now
    assert_eq!(
        trees_near(
            &generated,
            between(start, moved, 0.05),
            between(start, moved, 0.95),
            3.5
        ),
        0
    );
    // and the forest is back where the line was
    assert!(
        trees_near(
            &generated,
            between(start, old, 0.6),
            between(start, old, 0.95),
            3.5
        ) > 0
    );
    // nothing at all, bushes included, stands within 1 m of a pole
    for (pole, _) in poles(&generated) {
        assert!(
            generated
                .vegetation
                .iter()
                .all(|o| (o.x - pole.x).hypot(o.y - pole.y) >= 1.0)
        );
    }
    map.build(both);
    let world = map.world();
    let (objects, rest) = world.split_at(generated.objects.len());
    let (plants, wires) = rest.split_at(generated.vegetation.len());
    assert_eq!(wires.len(), generated.wires.len());
    assert_ne!(wires.len(), 0);
    assert!(objects.iter().all(|o| !o.model.contains("plants")));
    assert!(plants.iter().all(|o| o.model.contains("plants")));
    assert!(wires.iter().all(|o| o.model.contains("power_wire_50")));
}

/// The road and a line across it, the only one.
const ACROSS: Opts = Opts {
    line: false,
    crossing: true,
    ..ALL
};

/// The messages about wires over something.
fn wire_findings(generated: &Generated) -> Vec<&str> {
    generated
        .violations
        .iter()
        .filter(|v| v.rule == Rule::PowerWireLow)
        .map(|v| v.message.as_str())
        .collect()
}

#[test]
fn the_builds_own_road_pieces_are_no_placed_models() {
    let map = Map::new(ACROSS);
    let generated = map.generate(on());
    assert_ne!(generated.wires.len(), 0);
    assert!(
        generated.objects.iter().any(|o| o.model.contains("roads")),
        "the road has pieces"
    );
    assert_eq!(wire_findings(&generated), Vec::<&str>::new());
}

#[test]
fn a_users_model_under_the_wires_is_reported() {
    let map = Map::new(ACROSS);
    let mut edits = ObjectEdits::default();
    edits
        .add_model(NewModel {
            model: "dz\\rocks\\rock_big.p3d".to_string(),
            at: geo(&map, 494.0, 270.0),
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::Ground,
            earthwork: None,
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
    let generated = map.generate(on());
    let found = wire_findings(&generated);
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("The wires pass over a placed model")),
        "{found:?}"
    );
}

#[test]
fn a_road_piece_the_user_replaced_is_a_placed_model() {
    let map = Map::new(ACROSS);
    let built = map.generate(on());
    let under = built
        .objects
        .iter()
        .filter(|o| o.model.contains("roads"))
        .min_by(|a, b| {
            let off = |o: &&PlacedObject| (o.x - 481.0).hypot(o.y - 300.0);
            off(a).total_cmp(&off(b))
        })
        .unwrap();
    let mut edits = ObjectEdits::default();
    edits
        .set_object_edit(NewObjectEdit {
            object: under.id.clone().unwrap(),
            generated_model: under.model.clone(),
            generated_at: geo(&map, under.x, under.y),
            generated_yaw_deg: under.yaw.to_degrees(),
            edit: ObjectAction::Replaced {
                model: under.model.replace("city_25", "asf1_25"),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
    let generated = map.generate(on());
    let found = wire_findings(&generated);
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("The wires pass over a placed model")),
        "{found:?}"
    );
}

/// The pixel column of the DEM's `x` metres east, and back.
fn column_x(c: u32) -> f64 {
    MAP_M / 2.0 + (12.96 + (f64::from(c) + 0.5) * 0.00005 - CENTRE.1) * 75_100.0
}

/// A gravel track east to west along y = 500 whose 30 m middle (way 11) is a bridge over a river in a trough
/// `depth_m` deep, at half the height scale, and a `minor_line` along the trough over the deck.
fn bridge_map(depth_m: f32) -> Map {
    let map = Map::new(ALL);
    let nodes = [
        (50, lat_of(500.0), lon_of(100.0)),
        (51, lat_of(500.0), lon_of(400.0)),
        (52, lat_of(500.0), lon_of(430.0)),
        (53, lat_of(500.0), lon_of(900.0)),
        (54, lat_of(490.0), lon_of(418.0)),
        (55, lat_of(510.0), lon_of(418.0)),
        (400, lat_of(470.0), lon_of(410.0)),
        (401, lat_of(530.0), lon_of(410.0)),
    ];
    let track = vec![("highway", "track"), ("tracktype", "grade2")];
    let mut deck = track.clone();
    deck.push(("bridge", "yes"));
    let ways = [
        (10, vec![50, 51], track.clone()),
        (11, vec![51, 52], deck),
        (12, vec![52, 53], track),
        (13, vec![54, 55], vec![("waterway", "river")]),
        (40, vec![400, 401], vec![("power", "minor_line")]),
    ];
    let trough = dem_of(|c| {
        if (column_x(c) - 415.0).abs() < 11.0 {
            FLAT_M - depth_m
        } else {
            FLAT_M
        }
    });
    std::fs::write(map.proj.join("dem/flat.tif"), trough).unwrap();
    std::fs::write(map.proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::load(&map.proj).unwrap();
    p.scale.height = 0.5;
    p.save(&map.proj).unwrap();
    naves_export::osm_import::import(&map.proj, &p, true).unwrap();
    map
}

#[test]
fn a_bridge_deck_under_the_wires_counts() {
    // on the trough's floor the poles stand 4 m below the deck: no wires clear it, though they would clear the river
    let map = bridge_map(8.0);
    let generated = map.generate(on());
    assert_eq!(generated.spans.len(), 1);
    assert_eq!(poles(&generated).len(), 2);
    assert_eq!(generated.wires.len(), 0);
    assert_eq!(generated.power_report.unwrap().spans_without_wires, 1);
}

#[test]
fn the_offset_of_a_replaced_bridge_raises_its_deck() {
    let map = bridge_map(2.0);
    let built = map.generate(on());
    assert_eq!(built.wires.len(), 3, "{:?}", built.power_report);
    let span = built.spans.first().unwrap();
    let mut edits = ObjectEdits::default();
    edits
        .set_bridge(NewBridge {
            at: geo(&map, span.at.0, span.at.1),
            ways: vec![ElementId::Osm(11)],
            model: synthetic_catalog().bridges().first().unwrap().model.clone(),
            yaw_deg: None,
            offset_m: 8.0,
            earthwork: Earthwork::Fit,
            by: By::User,
        })
        .unwrap();
    edits.save(&map.proj).unwrap();
    let raised = map.generate(on());
    assert_eq!(raised.wires.len(), 0, "{:?}", raised.power_report);
}

/// A project with a straight single track at 500 m east and, 3 m beside it, a road held by `naves:keep=yes`, so that the
/// corridor step moves the track about 6 m west; a `minor_line` is drawn along where the track is built.
fn moved_track_map() -> Map {
    // the archive and the project, with no OpenStreetMap data yet
    let map = Map::new(Opts { osm: false, ..ALL });
    let proj = &map.proj;
    let mut nodes = Vec::new();
    let mut put = |id: i64, x: f64, y: f64| nodes.push((id, lat_of(y), lon_of(x)));
    put(100, 500.0, 200.0);
    put(110, 500.0, 800.0);
    put(1010, 503.0, 200.0);
    put(1011, 503.0, 800.0);
    for (k, id) in (0..6_u32).zip(700..) {
        put(id, LINE_X_M, 350.0 + 60.0 * f64::from(k));
    }
    let ways = vec![
        (100, vec![100, 110], vec![("railway", "rail")]),
        (101, vec![1010, 1011], vec![("highway", "track")]),
        (70, (700..706).collect(), vec![("power", "minor_line")]),
    ];
    std::fs::write(proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::load(proj).unwrap();
    p.sources.osm = vec!["osm/map.osm.pbf".into()];
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    let mut edits = WayEdits::default();
    edits.ways.push(WayEdit {
        id: ElementId::Osm(101),
        action: WayAction::Modify,
        tags: [
            ("highway", "track"),
            ("tracktype", "grade1"),
            ("naves:keep", "yes"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect(),
        nodes: [1010, 1011].into_iter().map(ElementId::Osm).collect(),
        base: None,
        by: By::User,
    });
    edits.save(proj).unwrap();
    map
}

/// Where the line of [`moved_track_map`] is drawn, in map metres east.
const LINE_X_M: f64 = 494.0;

#[test]
fn a_power_pole_keeps_off_a_railway_the_build_moved() {
    let map = moved_track_map();
    let out = map.generate(Stages {
        power: true,
        rail: true,
        corridor: true,
        ..Stages::default()
    });
    let project = Project::load(&map.proj).unwrap();
    let frame = MapGeo::new(&project).unwrap();
    let drawn: Vec<(f64, f64)> = [350.0, 650.0]
        .iter()
        .map(|&y| frame.to_map(lat_of(y), lon_of(LINE_X_M)).unwrap())
        .collect();
    let track: Vec<(f64, f64)> = out
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .map(|o| (o.x, o.y))
        .filter(|at| (drawn[0].1..=drawn[1].1).contains(&at.1))
        .collect();
    assert!(!track.is_empty(), "the map has a track");
    // the track was built about where the line is drawn
    for at in &track {
        let off = naves_core::railclear::distance_to(*at, &drawn).unwrap();
        assert!(off < 2.0, "the track at {at:?} is {off:.1} m from the line");
    }
    let poles = poles(&out);
    assert!(!poles.is_empty(), "the map has poles");
    // the pieces' places in order along the track: the line of the track as built
    let mut line = track.clone();
    line.sort_by(|a, b| a.1.total_cmp(&b.1));
    // a single bed is 5 m wide and a pole keeps 3 m from its edge
    let room = naves_core::rail::RAIL_BED_SINGLE_M / 2.0 + 3.0;
    for (pole, _) in &poles {
        if !(line[0].1..=line[line.len() - 1].1).contains(&pole.y) {
            continue;
        }
        let off = naves_core::railclear::distance_to((pole.x, pole.y), &line).unwrap();
        assert!(
            off >= room,
            "a pole at ({:.1}, {:.1}) stands {off:.1} m from the track",
            pole.x,
            pole.y
        );
    }
}

/// A project with a stream from west to east at 500 m north and, 1 m from its line, a road held by `naves:keep=yes`, so
/// that the corridor step moves the stream about 5.7 m south; a `minor_line` is drawn along where the stream is built.
fn moved_stream_map() -> Map {
    let map = Map::new(Opts { osm: false, ..ALL });
    let proj = &map.proj;
    let mut nodes = Vec::new();
    let mut put = |id: i64, x: f64, y: f64| nodes.push((id, lat_of(y), lon_of(x)));
    put(100, 100.0, STREAM_Y_M);
    put(110, 900.0, STREAM_Y_M);
    put(1010, 300.0, STREAM_Y_M + 4.0);
    put(1011, 700.0, STREAM_Y_M + 4.0);
    for (k, id) in (0..5_u32).zip(700..) {
        put(id, 380.0 + 60.0 * f64::from(k), STREAM_Y_M - STREAM_MOVE_M);
    }
    let ways = vec![
        (100, vec![100, 110], vec![("waterway", "stream")]),
        (101, vec![1010, 1011], vec![("highway", "secondary")]),
        (70, (700..705).collect(), vec![("power", "minor_line")]),
    ];
    std::fs::write(proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::load(proj).unwrap();
    p.sources.osm = vec!["osm/map.osm.pbf".into()];
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
    let mut edits = WayEdits::default();
    edits.ways.push(WayEdit {
        id: ElementId::Osm(101),
        action: WayAction::Modify,
        tags: [("highway", "secondary"), ("naves:keep", "yes")]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect(),
        nodes: [1010, 1011].into_iter().map(ElementId::Osm).collect(),
        base: None,
        by: By::User,
    });
    edits.save(proj).unwrap();
    map
}

/// Where the stream of [`moved_stream_map`] is drawn, in map metres north.
const STREAM_Y_M: f64 = 500.0;
/// How far south the step moves it, in metres.
const STREAM_MOVE_M: f64 = 5.7;

#[test]
fn a_power_pole_keeps_off_a_stream_the_build_moved() {
    let map = moved_stream_map();
    let out = map.generate(Stages {
        power: true,
        water: true,
        corridor: true,
        ..Stages::default()
    });
    let moved = out
        .corridor
        .as_ref()
        .unwrap()
        .moved
        .iter()
        .find(|m| m.id.starts_with("100#"))
        .map(|m| m.sideways_m)
        .unwrap_or_default();
    // the stream was built about where the line is drawn
    assert!(
        (moved - STREAM_MOVE_M).abs() < 1.0,
        "the stream moved {moved} m"
    );
    let frame = MapGeo::new(&Project::load(&map.proj).unwrap()).unwrap();
    let drawn: Vec<(f64, f64)> = [380.0, 620.0]
        .iter()
        .map(|&x| {
            frame
                .to_map(lat_of(STREAM_Y_M - STREAM_MOVE_M), lon_of(x))
                .unwrap()
        })
        .collect();
    let poles = poles(&out);
    assert!(!poles.is_empty(), "the map has poles");
    for (pole, _) in &poles {
        // the channel of a stream is more than 4 m wide at the top of its banks
        let off = naves_core::railclear::distance_to((pole.x, pole.y), &drawn).unwrap();
        assert!(
            off >= 2.0,
            "a pole at ({:.1}, {:.1}) stands {off:.1} m from the middle of the stream",
            pole.x,
            pole.y
        );
    }
}
