// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rock stage in the build: big rocks before the trees and stones between them, on a synthetic map with the
//! game's models faked, and with the stage off the world as it is without it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod kept;
mod osm_map;
mod pbo_pack;
mod plants_fake;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{ObjectId, PlacedObject, Tilt};
use naves_core::project::{BandSetting, Project};
use naves_core::project::{FillForm, FillSetting};
use naves_core::rocks::{
    BIG_ROCK_MODELS, EditedRocks, STONE_MODELS, big_rock_shapes, is_big_rock, rock_model,
};
use naves_core::seat::seat_lying;
use naves_core::surround::{KeptShape, Outline};
use naves_core::validate::Rule;
use naves_core::vegetation::tags::{Kind, SHIPPED_TAGS, read_tags};
use naves_export::build::build_with;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::plant_library::LIBRARY;
use naves_export::testing::FakeEnv;
use naves_export::vegetation_stage::plant_transform;
use naves_formats::odol::synthetic::boxed_model_bytes;
use naves_formats::wrp8::{EditableWorld, WorldObject};
use osm_map::{CENTRE, FLAT_M, MAP_M, dem, lat_of, lon_of, pbf};
use plants_fake::write_plants;

/// The bounding centre of every fake rock.
const CENTRE_OF: [f32; 3] = [0.3, 1.5, -0.2];
/// A model that is not a rock.
const FOREIGN: &str = "dz\\structures\\walls\\wall.p3d";

fn project(proj: &Path) {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    // 550 m in the west to 630 m in the east
    std::fs::write(proj.join("dem/slope.tif"), dem(0.08, FLAT_M)).unwrap();
    let mut nodes = Vec::new();
    let mut ways = Vec::new();
    let mut id = 100;
    let mut area = |way: i64,
                    (x0, y0, x1, y1): (f64, f64, f64, f64),
                    tags: Vec<(&'static str, &'static str)>| {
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
        ways.push((way, ring, tags));
    };
    let forest = || vec![("landuse", "forest"), ("leaf_type", "needleleaved")];
    area(60, (80.0, 80.0, 920.0, 440.0), forest());
    area(61, (80.0, 660.0, 920.0, 920.0), forest());
    area(62, (80.0, 460.0, 920.0, 640.0), vec![("natural", "scree")]);
    // grass that nobody farms, at the high end of the map
    area(
        63,
        (700.0, 930.0, 990.0, 995.0),
        vec![("natural", "grassland")],
    );
    id += 2;
    nodes.push((id - 1, lat_of(300.0), lon_of(20.0)));
    nodes.push((id, lat_of(300.0), lon_of(980.0)));
    ways.push((
        10,
        vec![id - 1, id],
        vec![("highway", "track"), ("surface", "gravel")],
    ));
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.sources.dem = vec!["dem/slope.tif".into()];
    p.sources.osm = vec!["osm/map.osm.pbf".into()];
    // a tree line and a belt within the heights of the map
    let band = |below_m: f64, trees: &[(&str, f64)], bushes: &[(&str, f64)]| {
        let map = |l: &[(&str, f64)]| l.iter().map(|&(n, v)| (n.to_owned(), v)).collect();
        BandSetting {
            below_m,
            broadleaved: 0.0,
            density: 1.0,
            trees: map(trees),
            bushes: map(bushes),
        }
    };
    p.vegetation.bands = vec![
        band(595.0, &[("picea", 1.0)], &[("picea", 1.0)]),
        band(610.0, &[], &[("pinus", 1.0)]),
    ];
    p.rocks.density = 4.0;
    std::fs::write(proj.join("osm/map.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    p.save(proj).unwrap();
    naves_export::osm_import::import(proj, &p, false).unwrap();
}

/// The archives of the rocks, on the client and the server; `grow` widens every model, and the model `without` is
/// left out.
fn write_models(env: &FakeEnv, grow: f64, without: &str) {
    let client = env.steam.join("steamapps/common/DayZ");
    for (pbo, prefix, addon) in [
        ("rocks", "DZ\\rocks", "DZ_Rocks"),
        ("rocks_bliss", "DZ\\rocks_bliss", "DZ_Rocks_Bliss"),
    ] {
        let below = format!("{}\\", prefix.to_ascii_lowercase());
        let mut files: Vec<(String, Vec<u8>)> = STONE_MODELS
            .iter()
            .chain(&BIG_ROCK_MODELS)
            .filter(|m| m.path != without)
            .filter_map(|m| {
                let inside = m.path.strip_prefix(&below)?;
                let local = |p: [f64; 3], extra: f64| {
                    #[expect(clippy::cast_possible_truncation, reason = "small test sizes")]
                    let v = [
                        (p[0] + extra) as f32 - CENTRE_OF[0],
                        p[1] as f32 - CENTRE_OF[1],
                        p[2] as f32 - CENTRE_OF[2],
                    ];
                    v
                };
                let bytes =
                    boxed_model_bytes(local(m.shape.min, 0.0), local(m.shape.max, grow), CENTRE_OF);
                Some((inside.replace('\\', "/"), bytes))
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
        pbo_pack::pack(&env.server, &format!("addons/{pbo}.pbo"), prefix, &files);
    }
}

struct Map {
    _dir: tempfile::TempDir,
    env: FakeEnv,
    proj: PathBuf,
}

impl Map {
    fn new() -> Map {
        let dir = tempfile::tempdir().unwrap();
        let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        project(&proj);
        write_models(&env, 0.0, "");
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

    fn report(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.proj.join("build/report.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

fn on() -> Stages {
    Stages {
        vegetation: true,
        rocks: true,
        ..Stages::default()
    }
}

fn off() -> Stages {
    Stages {
        rocks: false,
        ..on()
    }
}

fn rocks(generated: &Generated) -> Vec<(&PlacedObject, f32, Tilt)> {
    let r = &generated.rocks;
    assert_eq!(r.objects.len(), r.zeros_m.len());
    assert_eq!(r.objects.len(), r.tilts.len());
    r.objects
        .iter()
        .zip(&r.zeros_m)
        .zip(&r.tilts)
        .map(|((o, &z), &t)| (o, z, t))
        .collect()
}

/// What the big rocks of the build keep free.
fn shapes_of(generated: &Generated) -> Vec<KeptShape> {
    let big = generated.rocks.objects.iter().map(|o| {
        o.id.as_ref().is_some_and(is_big_rock)
            || rock_model(&o.model).is_some_and(|m| BIG_ROCK_MODELS.contains(m))
    });
    big_rock_shapes(&EditedRocks {
        big: big.collect(),
        objects: generated.rocks.clone(),
        ..EditedRocks::default()
    })
}

/// The rocks of one kind.
fn of_kind(generated: &Generated, big: bool) -> Vec<PlacedObject> {
    generated
        .rocks
        .objects
        .iter()
        .filter(|o| is_big_rock(o.id.as_ref().unwrap()) == big)
        .cloned()
        .collect()
}

fn trunks(generated: &Generated) -> Vec<(f64, f64)> {
    generated
        .vegetation
        .iter()
        .filter(|o| o.model.contains("\\t_"))
        .map(|o| (o.x, o.y))
        .collect()
}

fn geo(map: &Map, x: f64, y: f64) -> (f64, f64) {
    MapGeo::new(&map.load()).unwrap().to_geo(x, y).unwrap()
}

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

/// Moves a big rock by 30 m to the east, replaces a stone and deletes another; the three as they were.
fn edit_three(map: &Map, built: &Generated) -> (PlacedObject, PlacedObject, PlacedObject) {
    let big = of_kind(built, true).swap_remove(0);
    let stones = of_kind(built, false);
    let (replaced, deleted) = (
        stones.first().unwrap().clone(),
        stones.get(stones.len() / 2).unwrap().clone(),
    );
    edit(
        map,
        &big,
        ObjectAction::Moved {
            at: geo(map, big.x + 30.0, big.y),
            yaw_deg: 40.0,
        },
    );
    edit(
        map,
        &replaced,
        ObjectAction::Replaced {
            model: FOREIGN.to_string(),
        },
    );
    edit(map, &deleted, ObjectAction::Deleted);
    (big, replaced, deleted)
}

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

#[test]
fn switched_off_the_world_is_unchanged() {
    assert!(!Stages::default().rocks);
    let map = Map::new();
    let built = map.generate(on());
    let result = |map: &Map, stages: Stages| {
        let mission = map.build(stages);
        (
            map.staged("test.wrp"),
            map.staged("config.cpp"),
            files_below(&mission),
        )
    };
    let before = result(&map, off());
    assert!(map.report().get("rocks").is_none());
    edit_three(&map, &built);
    let file = std::fs::read(map.proj.join("edits/objects.toml")).unwrap();
    let after = result(&map, off());
    assert!(before.0 == after.0, "the world differs");
    assert_eq!(before.1, after.1);
    assert_eq!(before.2, after.2);
    // the edits wait in their file
    let waiting = map.generate(off());
    let warning = "3 edit(s) of rocks wait until rocks are built";
    assert!(
        waiting.warnings.iter().any(|w| w == warning),
        "{:?}",
        waiting.warnings
    );
    assert_eq!(waiting.rocks.objects, []);
    assert!(waiting.rock_report.is_none());
    assert_eq!(waiting.objects_report.edited, 0);
    assert_eq!(
        std::fs::read(map.proj.join("edits/objects.toml")).unwrap(),
        file
    );
    // without the vegetation there is no forest outline: the switch has no effect
    let alone = Stages {
        rocks: true,
        ..Stages::default()
    };
    assert_eq!(result(&map, alone), result(&map, Stages::default()));
}

#[test]
fn rocks_only_take_plants_away_around_big_rocks() {
    let map = Map::new();
    let with = map.generate(on());
    let without = map.generate(off());
    assert!(!of_kind(&with, true).is_empty() && !of_kind(&with, false).is_empty());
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
    assert_eq!(left.difference(&all).count(), 0, "plants are new");
    let shapes = shapes_of(&with);
    let gone: Vec<_> = without
        .vegetation
        .iter()
        .filter(|o| !left.contains(&key(o)))
        .collect();
    assert_ne!(gone.first(), None);
    for plant in gone {
        let near = shapes.iter().any(|shape| {
            let Outline::Ring { outer, .. } = &shape.outline else {
                panic!("{shape:?}");
            };
            distance_to(outer, (plant.x, plant.y)) < shape.trees_m + 0.01
        });
        assert!(near, "{plant:?} is missing far from any big rock");
    }
}

/// The distance from `p` to the ring, 0 inside.
fn distance_to(ring: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let sides = || ring.iter().zip(ring.iter().cycle().skip(1));
    let inside = sides()
        .filter(|&(a, b)| {
            (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0)
        })
        .count()
        % 2
        == 1;
    if inside {
        return 0.0;
    }
    sides()
        .map(|(a, b)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn trees_keep_1_m_from_a_big_rock() {
    let map = Map::new();
    let generated = map.generate(on());
    let trunks = trunks(&generated);
    assert!(trunks.len() > 1000, "{}", trunks.len());
    let shapes = shapes_of(&generated);
    assert_eq!(shapes.len(), of_kind(&generated, true).len());
    for shape in &shapes {
        assert_eq!((shape.trees_m, shape.bushes_m), (1.0, 0.5));
        let Outline::Ring { outer, .. } = &shape.outline else {
            panic!("{shape:?}");
        };
        let near = trunks.iter().find(|&&at| distance_to(outer, at) < 0.99);
        assert_eq!(near, None, "{shape:?}");
        // and no stone lies in a big rock
        let stone = of_kind(&generated, false)
            .into_iter()
            .find(|s| distance_to(outer, (s.x, s.y)) <= 0.0);
        assert_eq!(stone, None, "{shape:?}");
    }
    // the stones lie between the trunks
    for stone in of_kind(&generated, false) {
        assert!(
            trunks
                .iter()
                .all(|t| (t.0 - stone.x).hypot(t.1 - stone.y) > 0.3),
            "{stone:?}"
        );
    }
}

#[test]
fn a_rock_is_written_with_its_centre() {
    let map = Map::new();
    let generated = map.generate(on());
    map.build(on());
    let world = map.world();
    let built = rocks(&generated);
    assert!(built.iter().any(|(.., t)| t.angle > 0.02), "none leans");
    assert!(built.iter().any(|(o, ..)| (o.scale - 1.0).abs() > 0.1));
    let start = generated.objects.len();
    let records = world.get(start..start + built.len()).unwrap();
    for (record, &(object, zero, tilt)) in records.iter().zip(&built) {
        assert_eq!(record.model, object.model);
        let expected = kept::to_centre(plant_transform(object, zero, tilt), CENTRE_OF);
        assert!(
            kept::same(record.transform, expected),
            "{object:?}: {:?}, expected {expected:?}",
            record.transform
        );
    }
    assert!(map.report().get("rocks").is_some());
}

#[test]
fn a_moved_rock_is_seated_anew() {
    let map = Map::new();
    let built = map.generate(on());
    let (big, replaced, deleted) = edit_three(&map, &built);
    let edited = map.generate(on());
    assert_eq!(edited.objects_report.edited, 3);
    assert!(
        edited
            .violations
            .iter()
            .all(|v| v.rule != Rule::OrphanedEdit)
    );
    let find = |id: &Option<ObjectId>| rocks(&edited).into_iter().find(|(o, ..)| &o.id == id);
    assert!(find(&deleted.id).is_none(), "the deleted stone is there");

    let (moved, zero, tilt) = find(&big.id).unwrap();
    assert!(
        (moved.x - big.x - 30.0).hypot(moved.y - big.y) < 0.05,
        "{moved:?}"
    );
    assert!((moved.yaw.to_degrees() - 40.0).abs() < 1e-6);
    let model = rock_model(&moved.model).unwrap();
    let seat = seat_lying(
        &model.shape,
        (moved.x, moved.y),
        moved.yaw,
        moved.scale,
        25.0_f64.to_radians(),
        model.zero_sink_m * moved.scale,
        &edited.heightmap,
    );
    assert!((f64::from(zero) - seat.zero_m).abs() < 1e-3);
    assert!((tilt.angle - seat.tilt.angle).abs() < 1e-9);
    // the trees keep off it where it is now
    let shape = shapes_of(&edited)
        .into_iter()
        .find_map(|s| match s.outline {
            Outline::Ring { outer, .. } if distance_to(&outer, (moved.x, moved.y)) <= 0.0 => {
                Some(outer)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        trunks(&edited)
            .iter()
            .all(|&t| distance_to(&shape, t) >= 0.99)
    );

    let (other, zero, tilt) = find(&replaced.id).unwrap();
    assert_eq!(other.model, FOREIGN);
    let ground = edited.heightmap.sample_game(other.x, other.y);
    assert!((f64::from(zero) - ground).abs() < 1e-3 && tilt.angle.abs() < 1e-12);
}

#[test]
fn an_edit_of_a_rock_that_is_gone_is_kept_and_reported() {
    let map = Map::new();
    let mut gone = of_kind(&map.generate(on()), false).swap_remove(0);
    gone.id = Some("rock/stone:999:999/0".parse().unwrap());
    (gone.x, gone.y) = (500.0, 300.0);
    edit(
        &map,
        &gone,
        ObjectAction::Moved {
            at: geo(&map, 500.0, 550.0),
            yaw_deg: 0.0,
        },
    );
    let generated = map.generate(on());
    assert!(
        rocks(&generated)
            .iter()
            .any(|(o, ..)| o.id.is_none() && (o.x - 500.0).hypot(o.y - 550.0) < 0.05)
    );
    assert!(
        generated
            .violations
            .iter()
            .any(|v| v.rule == Rule::OrphanedEdit && v.message.contains("rock/stone:999:999/0"))
    );
}

#[test]
fn the_report_counts_rocks_by_ground() {
    let map = Map::new();
    map.build(on());
    let generated = map.generate(on());
    let report = map.report();
    let section = &report["rocks"];
    for (name, big) in [("stones", false), ("big_rocks", true)] {
        let counts = section[name].as_object().unwrap();
        let total = counts["total"].as_u64().unwrap();
        assert_eq!(total, of_kind(&generated, big).len() as u64, "{section}");
        assert!(total > 0, "{section}");
        let sum: u64 = counts
            .iter()
            .filter(|(ground, _)| *ground != "total")
            .map(|(_, n)| n.as_u64().unwrap())
            .sum();
        assert_eq!(sum, total, "{section}");
    }
    assert!(
        section["stones"]["low_rock"].as_u64().unwrap() > 0,
        "{section}"
    );
    assert!(
        section["stones"]["forest_low"].as_u64().unwrap() > 0,
        "{section}"
    );
    assert_eq!(
        generated.rock_report.unwrap().stones.total,
        of_kind(&generated, false).len()
    );
}

#[test]
fn a_rock_model_of_another_size_is_an_error() {
    let map = Map::new();
    write_models(&map.env, 0.2, "");
    let error = build_with(&map.proj, &map.env.tools(), on(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(error.contains("dz\\rocks"), "{error}");
    assert!(!map.proj.join("build/staging").exists());
    // the stage off, the models are not looked at
    map.build(off());
}

#[test]
fn two_builds_are_equal() {
    let map = Map::new();
    let read = |map: &Map| {
        let mission = map.build(on());
        (
            map.staged("test.wrp"),
            map.staged("config.cpp"),
            map.report(),
            files_below(&mission),
        )
    };
    let first = read(&map);
    assert!(
        String::from_utf8_lossy(&first.1)
            .to_lowercase()
            .contains("\"dz_rocks\"")
    );
    assert_eq!(first, read(&map));
}

#[test]
fn a_stone_replaced_by_a_big_rock_keeps_the_trees_off_and_moves_no_stone() {
    let map = Map::new();
    let before = map.generate(on());
    let big = BIG_ROCK_MODELS[0].path;
    // a stone in the forest with trunks near it
    let near = trunks(&before);
    let stone = of_kind(&before, false)
        .into_iter()
        .find(|s| near.iter().any(|t| (t.0 - s.x).hypot(t.1 - s.y) < 3.0))
        .unwrap();
    edit(
        &map,
        &stone,
        ObjectAction::Replaced {
            model: big.to_string(),
        },
    );
    let after = map.generate(on());
    let others = |g: &Generated| -> Vec<PlacedObject> {
        of_kind(g, false)
            .into_iter()
            .filter(|s| s.id != stone.id)
            .collect()
    };
    assert_eq!(others(&after), others(&before));
    assert!(
        after
            .violations
            .iter()
            .all(|v| v.rule != Rule::OrphanedEdit)
    );
    let shape = shapes_of(&after)
        .into_iter()
        .find_map(|s| match s.outline {
            Outline::Ring { outer, .. } if distance_to(&outer, (stone.x, stone.y)) <= 0.0 => {
                Some(outer)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        trunks(&after)
            .iter()
            .all(|&t| distance_to(&shape, t) >= 0.99)
    );
    let report = after.vegetation_report.unwrap();
    assert_eq!(report.trees, after.vegetation.len());
    assert_eq!(
        after.rock_report.unwrap().big_rocks.total,
        of_kind(&before, true).len() + 1
    );
}

/// A stone replaced by a big rock takes the trees at its place away. The edits of such trees still find them, and
/// no stone moves for the rock.
#[test]
fn edits_of_trees_under_a_replaced_stone_are_found() {
    let map = Map::new();
    let before = map.generate(on());
    let near = |s: &PlacedObject| -> Vec<PlacedObject> {
        before
            .vegetation
            .iter()
            .filter(|o| o.model.contains("\\t_") && (o.x - s.x).hypot(o.y - s.y) < 3.0)
            .cloned()
            .collect()
    };
    let (stone, trees) = of_kind(&before, false)
        .into_iter()
        .map(|s| (near(&s), s))
        .find(|(trees, _)| trees.len() >= 2)
        .map(|(trees, s)| (s, trees))
        .unwrap();
    let (deleted, moved) = (&trees[0], &trees[1]);
    edit(&map, deleted, ObjectAction::Deleted);
    let to = (moved.x + 0.5, moved.y);
    edit(
        &map,
        moved,
        ObjectAction::Moved {
            at: geo(&map, to.0, to.1),
            yaw_deg: 0.0,
        },
    );
    let stones = |g: &Generated| -> Vec<PlacedObject> {
        of_kind(g, false)
            .into_iter()
            .filter(|s| s.id != stone.id)
            .collect()
    };
    let edited = map.generate(on());
    edit(
        &map,
        &stone,
        ObjectAction::Replaced {
            model: BIG_ROCK_MODELS[0].path.to_string(),
        },
    );
    let after = map.generate(on());
    let orphan = after
        .violations
        .iter()
        .find(|v| v.rule == Rule::OrphanedEdit);
    assert_eq!(orphan, None);
    assert!(after.vegetation.len() < edited.vegetation.len());
    assert!(after.vegetation.iter().all(|o| o.id != deleted.id));
    let stands = after.vegetation.iter().find(|o| o.id == moved.id).unwrap();
    assert!((stands.x - to.0).hypot(stands.y - to.1) < 0.05);
    assert_eq!((&stands.model, stands.scale), (&moved.model, moved.scale));
    assert_eq!(stones(&after), stones(&edited));
    let report = after.vegetation_report.as_ref().unwrap();
    assert_eq!(report.trees, after.vegetation.len());
    assert_eq!(after.vegetation.len(), after.vegetation_heights.len());
}

/// The rocks take plants away between the edits and the slope pass: every plant that stays keeps its own height and
/// lean, and a plant of our library still lies on the slope and on the ground.
#[test]
fn a_library_plant_among_rocks_follows_the_slope() {
    let map = Map::new();
    let with_rocks = map.generate(on());
    // behind a plant that the rocks took away (see below); an upright one, because a bush in its place keeps its lean
    let (tree, _) = with_rocks
        .vegetation
        .iter()
        .zip(&with_rocks.vegetation_tilts)
        .rfind(|(_, tilt)| tilt.angle.abs() < f64::EPSILON)
        .unwrap();
    let flat = LIBRARY.first().unwrap().path;
    edit(
        &map,
        tree,
        ObjectAction::Replaced {
            model: flat.to_string(),
        },
    );
    let stands = |g: &Generated| -> BTreeMap<ObjectId, (PlacedObject, f32, Tilt)> {
        assert_eq!(g.vegetation.len(), g.vegetation_heights.len());
        assert_eq!(g.vegetation.len(), g.vegetation_tilts.len());
        g.vegetation
            .iter()
            .zip(&g.vegetation_heights)
            .zip(&g.vegetation_tilts)
            .map(|((o, &h), &t)| (o.id.clone().unwrap(), (o.clone(), h, t)))
            .collect()
    };
    let rocky = map.generate(on());
    let bare = map.generate(off());
    let (after, without) = (stands(&rocky), stands(&bare));
    // the rocks took a plant away that comes before the chosen one, so its place in the lists is not that of the build
    // without rocks
    let ids = || bare.vegetation.iter().map(|o| o.id.as_ref().unwrap());
    let removed = ids().position(|id| !after.contains_key(id)).unwrap();
    let chosen = ids().position(|id| Some(id) == tree.id.as_ref()).unwrap();
    assert!(removed < chosen, "{removed}, {chosen}");
    assert!(
        after
            .iter()
            .all(|(id, plant)| without.get(id) == Some(plant))
    );
    let (plant, height, tilt) = &after[tree.id.as_ref().unwrap()];
    assert_eq!(plant.model, flat);
    assert!((tilt.angle - 0.08_f64.atan()).abs() < 1e-3, "{tilt:?}");
    let ground = rocky.heightmap.sample_game(plant.x, plant.y);
    assert!((ground - f64::from(*height)).abs() < 1e-3);
}

/// Stones give way to every plant, to a bush as to a tree.
#[test]
fn stones_keep_off_the_bushes() {
    let map = Map::new();
    let dead = read_tags(SHIPPED_TAGS)
        .unwrap()
        .into_iter()
        .find(|(path, t)| t.kind == Kind::Dead && path.starts_with("dz\\plants\\"))
        .unwrap()
        .0;
    let mut p = map.load();
    p.fills.push(FillSetting {
        id: "undergrowth".into(),
        form: FillForm::Bush,
        spacing_m: 1.0,
        density_per_ha: 2000.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (1.0, 1.0),
        tilt_deg: 0.0,
        models: BTreeMap::from([(dead.clone(), 1.0)]),
    });
    p.save(&map.proj).unwrap();
    let generated = map.generate(on());
    let bushes = generated
        .vegetation
        .iter()
        .filter(|o| o.model.eq_ignore_ascii_case(&dead))
        .count();
    assert!(bushes > 1000, "{bushes}");
    let stones = of_kind(&generated, false);
    assert_ne!(stones.len(), 0);
    let near = stones.iter().find(|s| {
        generated
            .vegetation
            .iter()
            .any(|o| (o.x - s.x).hypot(o.y - s.y) < 0.3)
    });
    assert_eq!(near, None);
}

#[test]
fn natural_grass_high_up_gets_stones() {
    let map = Map::new();
    let generated = map.generate(on());
    let on_grass = of_kind(&generated, false)
        .iter()
        .filter(|s| (800.0..960.0).contains(&s.x) && (940.0..975.0).contains(&s.y))
        .count();
    assert!(on_grass > 0);
}

#[test]
fn a_rock_replaced_by_another_rock_lies_on_the_ground() {
    let map = Map::new();
    let stone = of_kind(&map.generate(on()), false).swap_remove(0);
    let other = STONE_MODELS.iter().find(|m| m.path != stone.model).unwrap();
    edit(
        &map,
        &stone,
        ObjectAction::Replaced {
            model: other.path.to_string(),
        },
    );
    let edited = map.generate(on());
    let (object, zero, tilt) = rocks(&edited)
        .into_iter()
        .find(|(o, ..)| o.id == stone.id)
        .unwrap();
    assert_eq!(object.model, other.path);
    let seat = seat_lying(
        &other.shape,
        (object.x, object.y),
        object.yaw,
        object.scale,
        25.0_f64.to_radians(),
        other.zero_sink_m * object.scale,
        &edited.heightmap,
    );
    assert!((f64::from(zero) - seat.zero_m).abs() < 1e-3);
    assert!((tilt.angle - seat.tilt.angle).abs() < 1e-9);
    map.build(on());
    let expected = kept::to_centre(plant_transform(object, zero, tilt), CENTRE_OF);
    assert!(
        map.world()
            .iter()
            .any(|r| r.model == object.model && kept::same(r.transform, expected))
    );
}

#[test]
fn a_missing_rock_model_stops_the_build_and_is_named() {
    let map = Map::new();
    let used = of_kind(&map.generate(on()), false).swap_remove(0).model;
    write_models(&map.env, 0.0, &used);
    let error = build_with(&map.proj, &map.env.tools(), on(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(error.contains(&used), "{error}");
    assert!(!map.proj.join("build/staging").exists());
}
