// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The power line stage in the build: poles and wires of a `minor_line` on a synthetic map, with the game's models
//! faked, and with the stage off the world as it is without it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod common;

use std::path::{Path, PathBuf};

use common::{CENTRE, FLAT_M, MAP_M, dem, lat_of, lon_of, pbf};
use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;
use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{ObjectId, PlacedObject};
use naves_core::power::models::{MODELS, pole_model};
use naves_core::project::Project;
use naves_core::validate::Rule;
use naves_core::vegetation::tags::{SHIPPED_TAGS, read_tags};
use naves_export::build::build_with;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::testing::FakeEnv;
use naves_formats::odol::synthetic::model_bytes;
use naves_formats::wrp8::{EditableWorld, WorldObject};

const ARCHIVE: &str = "addons/structures_industrial_bliss.pbo";
const ADDON: &str = "DZ_Structures_Bliss_Industrial";
const WOOD5: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d";
const WOOD5_END: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_end.p3d";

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
}

const ALL: Opts = Opts {
    road: true,
    line: true,
    osm: true,
    forest: false,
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
    bytes
}

/// The sizes of the pole models as the game has them: half the width of the crossbar, half the height, and half the
/// depth, which is the base's but for the joint pole, whose lower arm reaches further.
fn sizes() -> Vec<(&'static str, [f64; 3])> {
    MODELS
        .iter()
        .map(|m| {
            let depth = if m.lower.is_some() {
                1.226
            } else {
                m.half_base_m
            };
            (m.path, [1.5, m.half_height_m, depth])
        })
        .collect()
}

/// The pole archive at `rel` below the fake server with a model for each of `models`.
fn write_poles(server: &Path, rel: &str, models: &[(&str, [f64; 3])]) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(
        tree.path().join("$PBOPREFIX$"),
        "DZ\\structures_bliss\\industrial",
    )
    .unwrap();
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
    with.build(Stages::default());
    without.build(Stages::default());
    assert_eq!(with.staged("test.wrp"), without.staged("test.wrp"));
    assert_eq!(with.config(), without.config());
    assert!(with.report().get("power").is_none());
    let generated = with.generate(Stages::default());
    assert_eq!(generated.wires.len(), 0);
    assert!(generated.power_report.is_none());
    assert_eq!(poles(&generated).len(), 0);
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
            "high_lines_skipped",
        ] {
            assert_eq!(power[key], 0, "{key}: {power}");
        }
        assert_eq!(power["length_m"], 0.0);
    }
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
            [1.5, 5.0, 0.63],
            "is 10.00 m tall, Náves knows it with 9.22 m",
        ),
        (
            [1.5, 4.61, 0.90],
            "is 1.80 m wide at its base, Náves knows it with 1.26 m",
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
fn a_model_within_5_cm_of_the_table_passes() {
    let map = Map::bare(ALL);
    let models: Vec<_> = sizes()
        .into_iter()
        .map(|(path, [x, y, z])| (path, [x, y + 0.04, z + 0.04]))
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
