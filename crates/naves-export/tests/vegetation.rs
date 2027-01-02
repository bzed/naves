// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The vegetation stage in the build: the forest of an OpenStreetMap area on a synthetic map, kept off a road, a lot and
//! a placed model, and with the stage off the build as it was (the objects, ground classes, terrain and the keys of
//! `report.json`, pinned by a digest; not the written files).

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    reason = "test helper code; failing loudly is the point"
)]

mod osm_map;
mod pbo_pack;

use std::io::Cursor;
use std::path::{Path, PathBuf};

use dayzmake_core::config::{Config, ConfigEntry};
use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::rvmat::Rvmat;
use dayzmake_core::sign::{BIPublicKey, BISign};
use dayzmake_core::warning::Warnings;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::climate::Climate;
use naves_core::edits::{
    By, ClassSet, GroundEdits, HeightMode, NewGroundArea, NewModel, NewObjectEdit, ObjectAction,
    ObjectEdits,
};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::ObjectId;
use naves_core::objects::PlacedObject;
use naves_core::project::{BandSetting, Project, TreeCoverFile};
use naves_core::surface::SurfaceClass;
use naves_core::validate::Rule;
use naves_core::vegetation::VegetationReport;
use naves_core::vegetation::bands::TreeLineProfile;
use naves_core::vegetation::tags::{Kind, SHIPPED_TAGS, read_tags};
use naves_export::build::{BuildError, build_with};
use naves_export::generate::{Generated, Stages, generate_with, read_source};
use naves_export::plant_library::{
    LIBRARY, LIBRARY_ADDON, LIBRARY_FILES, LIBRARY_PREFIX, library_model,
};
use naves_export::staged_models::bounding_centre;
use naves_export::testing::FakeEnv;
use naves_export::vegetation_stage::{
    Feet, SINK_PER_SLOPE_M, Tilt, VegetationBuilt, follow_slope, plant_transform,
};
use naves_formats::odol::synthetic::{boxed_model_bytes, model_bytes};
use naves_formats::wrp8::EditableWorld;
use osm_map::{CENTRE, FLAT_M, MAP_M, dem, lat_of, lon_of, pbf};
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

// --- the synthetic map -------------------------------------------------------------------------------------------

/// An 8-bit GeoTIFF on the pixel grid of [`dem`] from `west` on: every column has the value `value(column)`.
fn cover_tiff(west: f64, value: impl Fn(u32) -> u8) -> Vec<u8> {
    let (north, pixel) = (47.56, 0.00005);
    let (columns, rows) = (600_u32, 400_u32);
    let data: Vec<u8> = (0..rows)
        .flat_map(|_| (0..columns).map(&value).collect::<Vec<_>>())
        .collect();
    let mut cur = Cursor::new(Vec::new());
    {
        let mut enc = TiffEncoder::new(&mut cur).unwrap();
        let mut img = enc.new_image::<colortype::Gray8>(columns, rows).unwrap();
        let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, 4326];
        img.encoder()
            .write_tag(Tag::ModelPixelScaleTag, &[pixel, pixel, 0.0][..])
            .unwrap();
        img.encoder()
            .write_tag(
                Tag::ModelTiepointTag,
                &[0.0, 0.0, 0.0, west, north, 0.0][..],
            )
            .unwrap();
        img.encoder()
            .write_tag(Tag::GeoKeyDirectoryTag, &keys[..])
            .unwrap();
        img.write_data(&data).unwrap();
    }
    cur.into_inner()
}

/// The west edge of [`dem`] and of the tree cover that lies on the map.
const WEST: f64 = 12.96;

/// An entry of `sources.tree_cover` named `treecover/<name>`, with the credit `Credit <name>`.
fn listed(name: &str, licence: &str, non_commercial: bool) -> TreeCoverFile {
    TreeCoverFile {
        path: format!("treecover/{name}").into(),
        attribution: format!("Credit {name}"),
        licence: licence.to_string(),
        non_commercial,
        low_growth: false,
    }
}

/// Writes `tiff` as the file of `entry`, lists it and saves the project.
fn list_cover(proj: &Path, p: &mut Project, entry: TreeCoverFile, tiff: &[u8]) {
    std::fs::create_dir_all(proj.join("treecover")).unwrap();
    std::fs::write(proj.join(&entry.path), tiff).unwrap();
    p.sources.tree_cover.push(entry);
    p.save(proj).unwrap();
}

/// The forest of the map and the car park in it, in map metres (the road runs from west to east at about 300 m).
const FOREST: (f64, f64) = (100.0, 900.0);
const LOT: (f64, f64) = (600.0, 800.0);
/// The place of the placed model.
const MODEL_AT: (f64, f64) = (300.0, 700.0);

/// More OpenStreetMap data for the tests that need it.
#[derive(Clone, Copy, PartialEq)]
enum Extras {
    /// Nothing.
    None,
    /// A power line through the forest and a small patch of trees east of it (a tree group).
    Furniture,
    /// The furniture, and a road and another small patch of trees, nowhere near the first ones, the patch south.
    FurnitureAndUnrelated,
    /// The forest has a leaf type from OpenStreetMap, a park lies in it and a row of oaks stands beside it.
    Typed,
    /// A railway through the forest at [`RAIL_Y`], in three ways whose 40 m middle one is a bridge.
    Rail,
    /// The railway of [`Extras::Rail`] and, at [`UNLAID_AT`], a stretch too short for any piece of track.
    RailAndUnlaid,
    /// A river through the forest at [`RIVER_Y`] and a ditch at [`DITCH_Y`].
    Water,
    /// A railway with a right-angled corner, which the rail stage widens, and a row of oaks along its first leg.
    RailCorner,
}

/// Where the stretch of [`Extras::RailAndUnlaid`] starts, its length in metres.
const UNLAID_AT: (f64, f64) = (300.0, 700.0);
const UNLAID_LEN: f64 = 40.0;

/// The railway of [`Extras::Rail`] runs from west to east at this y, its bridge between these x.
const RAIL_Y: f64 = 500.0;
const RAIL_BRIDGE: (f64, f64) = (400.0, 440.0);

/// The river and the dry ditch of [`Extras::Water`] run from west to east at these y.
const RIVER_Y: f64 = 500.0;
const DITCH_Y: f64 = 620.0;

/// What differs between the projects of the tests.
#[derive(Clone, Copy)]
struct Opts {
    /// `[vegetation] density`.
    density: f64,
    /// The rise of the ground towards the east, metres per metre.
    slope: f64,
    /// The height at the west edge, in metres.
    base_m: f32,
    /// A river under a bridge in the middle of the road (the road is then three ways).
    bridge: bool,
    /// What the OpenStreetMap data has besides the forest, the road and the car park.
    extras: Extras,
    /// The climate of the map.
    climate: Climate,
    /// `[vegetation] tree_line_profile`.
    profile: Option<TreeLineProfile>,
    /// The install has the Nasdara plant archive.
    nasdara: bool,
    /// The tag file of the project takes our own plants out of the belt, which then has the stand-ins of the game.
    stand_ins: bool,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            density: 0.25,
            slope: 0.0,
            base_m: FLAT_M,
            bridge: false,
            extras: Extras::None,
            climate: Climate::Temperate,
            profile: None,
            nasdara: false,
            stand_ins: false,
        }
    }
}

type Nodes = Vec<(i64, f64, f64)>;
type Ways = Vec<(i64, Vec<i64>, Vec<(&'static str, &'static str)>)>;

/// The corners of a box, from its x and y range, as nodes numbered from `base`.
fn corner_of(base: i64, ((x0, x1), (y0, y1)): ((f64, f64), (f64, f64))) -> Nodes {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| (base + i64::try_from(i).unwrap(), lat_of(y), lon_of(x)))
        .collect()
}

/// What `furniture` and `unrelated` of `opts` add to the OpenStreetMap data.
fn add_extras(opts: Opts, nodes: &mut Nodes, ways: &mut Ways) {
    if matches!(opts.extras, Extras::Rail | Extras::RailAndUnlaid) {
        let rail = vec![("railway", "rail")];
        let mut deck = rail.clone();
        deck.push(("bridge", "yes"));
        for (id, x) in [
            (80, 110.0),
            (81, RAIL_BRIDGE.0),
            (82, RAIL_BRIDGE.1),
            (83, 890.0),
        ] {
            nodes.push((id, lat_of(RAIL_Y), lon_of(x)));
        }
        ways.push((40, vec![80, 81], rail.clone()));
        ways.push((41, vec![81, 82], deck));
        ways.push((42, vec![82, 83], rail.clone()));
        if opts.extras == Extras::RailAndUnlaid {
            nodes.push((84, lat_of(UNLAID_AT.1), lon_of(UNLAID_AT.0)));
            nodes.push((85, lat_of(UNLAID_AT.1), lon_of(UNLAID_AT.0 + UNLAID_LEN)));
            nodes.push((86, lat_of(UNLAID_AT.1 + 3.0), lon_of(UNLAID_AT.0)));
            ways.push((43, vec![84, 85, 86], rail));
        }
    }
    if opts.extras == Extras::Water {
        for (id, y, kind) in [(95, RIVER_Y, "river"), (97, DITCH_Y, "ditch")] {
            nodes.push((id, lat_of(y), lon_of(110.0)));
            nodes.push((id + 1, lat_of(y), lon_of(890.0)));
            ways.push((id, vec![id, id + 1], vec![("waterway", kind)]));
        }
    }
    if opts.extras == Extras::RailCorner {
        for (id, x, y) in [
            (90, 150.0, 650.0),
            (91, 450.0, 650.0),
            (92, 600.0, 800.0),
            (93, 150.0, 656.0),
            (94, 490.0, 656.0),
        ] {
            nodes.push((id, lat_of(y), lon_of(x)));
        }
        ways.push((50, vec![90, 91, 92], vec![("railway", "rail")]));
        ways.push((
            51,
            vec![93, 94],
            vec![("natural", "tree_row"), ("species", "Quercus robur")],
        ));
    }
    if opts.extras == Extras::Typed {
        for way in ways.iter_mut().filter(|w| w.0 == 200) {
            way.2.push(("leaf_type", "broadleaved"));
        }
        nodes.extend(corner_of(320, ((200.0, 260.0), (700.0, 760.0))));
        ways.push((22, vec![320, 321, 322, 323, 320], vec![("leisure", "park")]));
        nodes.push((62, lat_of(150.0), lon_of(950.0)));
        nodes.push((63, lat_of(450.0), lon_of(950.0)));
        // a long hedge inside the leaf-typed forest: its bushes stand where OSM gave the forest a leaf type, and are
        // not the forest's plants
        nodes.push((64, lat_of(550.0), lon_of(150.0)));
        nodes.push((65, lat_of(550.0), lon_of(550.0)));
        ways.push((24, vec![64, 65], vec![("barrier", "hedge")]));
        ways.push((
            23,
            vec![62, 63],
            vec![("natural", "tree_row"), ("species", "Quercus robur")],
        ));
    }
    if matches!(
        opts.extras,
        Extras::Furniture | Extras::FurnitureAndUnrelated
    ) {
        nodes.push((60, lat_of(600.0), lon_of(120.0)));
        nodes.push((61, lat_of(600.0), lon_of(880.0)));
        ways.push((20, vec![60, 61], vec![("power", "line")]));
        nodes.extend(corner_of(300, ((950.0, 970.0), (500.0, 520.0))));
        ways.push((
            21,
            vec![300, 301, 302, 303, 300],
            vec![("landuse", "forest")],
        ));
    }
    if opts.extras == Extras::FurnitureAndUnrelated {
        nodes.push((70, lat_of(100.0), lon_of(950.0)));
        nodes.push((71, lat_of(400.0), lon_of(950.0)));
        ways.push((30, vec![70, 71], vec![("highway", "service")]));
        nodes.extend(corner_of(310, ((30.0, 50.0), (30.0, 50.0))));
        ways.push((
            31,
            vec![310, 311, 312, 313, 310],
            vec![("landuse", "forest")],
        ));
    }
}

/// A project of 1000 m: a forest of OpenStreetMap, a service road through it and a car park in it.
fn project(proj: &Path) -> Project {
    project_with(proj, Opts::default())
}

fn project_with(proj: &Path, opts: Opts) -> Project {
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    std::fs::create_dir_all(proj.join("osm")).unwrap();
    std::fs::write(proj.join("dem/flat.tif"), dem(opts.slope, opts.base_m)).unwrap();
    let corner = |base: i64, (lo, hi): (f64, f64)| -> Vec<(i64, f64, f64)> {
        [(lo, lo), (hi, lo), (hi, hi), (lo, hi)]
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| (base + i64::try_from(i).unwrap(), lat_of(y), lon_of(x)))
            .collect()
    };
    let mut nodes = corner(200, FOREST);
    nodes.extend(corner(100, LOT));
    nodes.push((50, lat_of(300.0), lon_of(100.0)));
    nodes.push((51, lat_of(300.0), lon_of(900.0)));
    let mut ways = vec![
        (10, vec![50, 51], vec![("highway", "service")]),
        (
            100,
            vec![100, 101, 102, 103, 100],
            vec![("amenity", "parking"), ("surface", "asphalt")],
        ),
        (
            200,
            vec![200, 201, 202, 203, 200],
            vec![("landuse", "forest")],
        ),
    ];
    if opts.bridge {
        // the road is a track in three ways, the 30 m middle one a bridge over a river
        let track = vec![("highway", "track"), ("tracktype", "grade2")];
        let mut deck = track.clone();
        deck.push(("bridge", "yes"));
        nodes.retain(|n| n.0 != 51);
        nodes.extend([
            (51, lat_of(300.0), lon_of(400.0)),
            (52, lat_of(300.0), lon_of(430.0)),
            (53, lat_of(300.0), lon_of(900.0)),
            (54, lat_of(290.0), lon_of(415.0)),
            (55, lat_of(310.0), lon_of(415.0)),
        ]);
        ways.retain(|w| w.0 != 10);
        ways.extend([
            (10, vec![50, 51], track.clone()),
            (11, vec![51, 52], deck),
            (12, vec![52, 53], track),
            (13, vec![54, 55], vec![("waterway", "river")]),
        ]);
    }
    add_extras(opts, &mut nodes, &mut ways);
    std::fs::write(proj.join("osm/forest.osm.pbf"), pbf(&nodes, &ways)).unwrap();
    let mut p = Project::new("Test", CENTRE.0, CENTRE.1, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p.grid.terrain_size = 512;
    p.grid.land_size = 64;
    p.vegetation.density = opts.density;
    p.climate = opts.climate;
    p.vegetation.tree_line_profile = opts.profile;
    p.sources.dem = vec!["dem/flat.tif".into()];
    p.sources.osm = vec!["osm/forest.osm.pbf".into()];
    p.save(proj).unwrap();
    if opts.stand_ins {
        let tags = LIBRARY.map(|model| {
            format!(
                "'{}' = {{ species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 1, \
                 stand = 'solitary', climate = [], belt = true }}\n",
                model.path
            )
        });
        std::fs::write(proj.join("vegetation-tags.toml"), tags.concat()).unwrap();
    }
    naves_export::osm_import::import(proj, &p, false).unwrap();
    // a model of the user's in the forest
    let mut edits = ObjectEdits::default();
    edits
        .add_model(NewModel {
            model: "dz\\rocks\\rock_big.p3d".to_string(),
            at: (lat_of(MODEL_AT.1), lon_of(MODEL_AT.0)),
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::Ground,
            earthwork: None,
            by: By::User,
        })
        .unwrap();
    edits.save(proj).unwrap();
    p
}

/// A model whose bounding box is a tree's: `half` m to either side of its foot and 10 m above and below it.
fn plant_model_of(half: f32) -> Vec<u8> {
    with_box(
        model_bytes(&[("x", [0.0; 3])]),
        [-half, -10.0, -half, half, 10.0, half],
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

/// The archive `rel` of the fake server, with prefix `prefix` and a model for every tag of the shipped tag file that
/// lies in `inside` (the model path's start).
fn write_archive(server: &Path, rel: &str, prefix: &str, models: &str) {
    write_archive_of(server, rel, prefix, models, &plant_model_of(3.0));
}

/// [`write_archive`] with the model file `model` for every tag.
fn write_archive_of(server: &Path, rel: &str, prefix: &str, models: &str, model: &[u8]) {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let files: Vec<(&str, Vec<u8>)> = tags
        .keys()
        .filter_map(|path| Some((path.strip_prefix(models)?, model.to_vec())))
        .collect();
    write_models(server, rel, prefix, &files);
}

/// The archive `rel` of the fake server, with prefix `prefix` and `models`: the path inside it and the model file.
fn write_models(server: &Path, rel: &str, prefix: &str, models: &[(&str, Vec<u8>)]) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("$PBOPREFIX$"), prefix).unwrap();
    for (inside, model) in models {
        let file = tree.path().join(inside.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, model).unwrap();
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

/// `addons/plants.pbo` of the fake server, with a model for every tag of the shipped tag file that lies in it.
fn write_plants_archive(server: &Path) {
    write_archive(server, "addons/plants.pbo", "DZ\\plants", "dz\\plants\\");
}

/// The archive of the fake client with the rock that `edits/objects.toml` places in these tests.
fn write_rock_archive(env: &FakeEnv) {
    pbo_pack::pack(
        &env.steam.join("steamapps/common/DayZ"),
        "Addons/rocks.pbo",
        "DZ\\rocks",
        &[("rock_big.p3d", plant_model_of(3.0))],
    );
}

/// The Nasdara archive of the fake server.
fn write_nasdara_archive(server: &Path) {
    write_archive(
        server,
        "nasdara/addons/plants_nasdara.pbo",
        "DZ\\plants_takistan",
        "dz\\plants_takistan\\",
    );
}

fn quiet(_: &str) {}

/// The fake tools, with the plant archive, and the project.
fn setup() -> (tempfile::TempDir, FakeEnv, PathBuf, Project) {
    setup_with(Opts::default())
}

fn setup_with(opts: Opts) -> (tempfile::TempDir, FakeEnv, PathBuf, Project) {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    write_plants_archive(&env.server);
    write_rock_archive(&env);
    if opts.nasdara {
        write_nasdara_archive(&env.server);
    }
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let p = project_with(&proj, opts);
    (dir, env, proj, p)
}

fn on() -> Stages {
    Stages {
        vegetation: true,
        ..Stages::NO_PLANTS
    }
}

fn off() -> Stages {
    Stages {
        vegetation: false,
        ..Stages::NO_PLANTS
    }
}

fn planted() -> (tempfile::TempDir, FakeEnv, PathBuf, Project, Generated) {
    let (dir, env, proj, p) = setup();
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    (dir, env, proj, p, generated)
}

/// The build of [`planted`] for the tests that only read it: one build for all tests of the process.
fn shared_build() -> &'static Generated {
    static BUILD: std::sync::OnceLock<Generated> = std::sync::OnceLock::new();
    BUILD.get_or_init(|| planted().4)
}

/// A digest (FNV-1a) of the plants of a build: model, place, turn, size and height, to the millimetre.
fn plants_digest(generated: &Generated) -> (usize, u64) {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for (o, h) in generated
        .vegetation
        .iter()
        .zip(&generated.vegetation_heights)
    {
        let line = format!(
            "{}|{:.3}|{:.3}|{:.3}|{:.3}|{h:.3};",
            o.model, o.x, o.y, o.yaw, o.scale
        );
        for byte in line.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    (generated.vegetation.len(), hash)
}

/// The ground under the forest does not move a plant: the digest of the plants of this map as the build made them
/// before the floor followed the stands (f863034f). Change it only together with a change of the placement itself.
#[test]
fn the_plants_of_the_test_map_are_those_of_before_the_floor_followed_the_stands() {
    let generated = shared_build();
    assert_eq!(plants_digest(generated), PLANTS_DIGEST);
}

/// [`plants_digest`] of the test map without tree cover.
const PLANTS_DIGEST: (usize, u64) = (5977, 11_871_482_254_755_423_282);

fn staged_world(proj: &Path) -> EditableWorld {
    let bytes = std::fs::read(proj.join("build/staging/P/naves/worlds/test/test.wrp")).unwrap();
    EditableWorld::read(&mut &bytes[..]).unwrap()
}

fn model_of(generated: &Generated) -> Vec<&PlacedObject> {
    generated.objects.iter().collect()
}

// --- the stage on ---------------------------------------------------------------------------------------------------

#[test]
fn with_it_on_a_forest_has_trees() {
    let generated = shared_build();
    assert!(
        generated.vegetation.len() > 500,
        "{} trees",
        generated.vegetation.len()
    );
    assert_eq!(
        generated.vegetation.len(),
        generated.vegetation_heights.len()
    );
    assert_eq!(generated.vegetation.len(), generated.vegetation_tilts.len());
    // a tree stands on the flat ground, sunk by nothing
    assert!(
        generated
            .vegetation_heights
            .iter()
            .all(|h| (f64::from(*h) - f64::from(FLAT_M)).abs() < 0.01)
    );
    // every tree is one of the game's plant models
    assert!(
        generated
            .vegetation
            .iter()
            .all(|o| o.model.starts_with("dz\\plants\\"))
    );
    // and the forest is where OpenStreetMap drew it
    assert!(
        generated
            .vegetation
            .iter()
            .filter(|o| {
                let inside = |v: f64| (FOREST.0 - 40.0..FOREST.1 + 40.0).contains(&v);
                inside(o.x) && inside(o.y)
            })
            .count()
            * 10
            > generated.vegetation.len() * 9
    );
}

#[test]
fn trees_are_not_in_generated_objects() {
    let generated = shared_build();
    assert!(generated.vegetation.len() > 10);
    assert!(
        model_of(generated)
            .iter()
            .all(|o| !o.model.contains("plants"))
    );
    assert!(
        generated
            .objects
            .iter()
            .all(|o| o.id.as_ref().is_none_or(|id| id.preset != "veg"))
    );
}

/// How far `at` lies from the segment `a` to `b`.
fn segment_distance(at: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (at.0 - a.0 - along * dx).hypot(at.1 - a.1 - along * dy)
}

/// The two ends of the one road of the map, as OpenStreetMap draws it.
fn road_ends(generated: &Generated) -> ((f64, f64), (f64, f64)) {
    let line = &generated.features.first().unwrap().points;
    (*line.first().unwrap(), *line.last().unwrap())
}

#[test]
fn no_tree_on_a_road_piece_a_lot_or_a_placed_model() {
    let generated = shared_build();
    assert!(generated.vegetation.len() > 10);
    // the road: nothing within 2 m of its line (its pieces are 6 m wide at most, and the line was not moved)
    let (from, to) = road_ends(generated);
    let near_road: Vec<(f64, f64)> = generated
        .vegetation
        .iter()
        .filter(|o| segment_distance((o.x, o.y), from, to) < 2.0)
        .map(|o| (o.x, o.y))
        .collect();
    assert!(
        near_road.is_empty(),
        "a tree stands on the road: {near_road:?}"
    );
    // the lot, a little smaller than the square so that the map's skew cannot matter
    let (lo, hi) = (LOT.0 + 15.0, LOT.1 - 15.0);
    assert!(
        generated
            .vegetation
            .iter()
            .all(|o| !((lo..hi).contains(&o.x) && (lo..hi).contains(&o.y))),
        "a tree stands in the car park"
    );
    // the placed model: none inside its 2 m square
    let model = generated
        .objects
        .iter()
        .find(|o| o.model.ends_with("rock_big.p3d"))
        .expect("the placed model is in the world");
    assert!(
        generated
            .vegetation
            .iter()
            .all(|o| (o.x - model.x).abs() > 1.0 || (o.y - model.y).abs() > 1.0),
        "a tree stands on the placed model"
    );
}

#[test]
fn the_forest_floor_is_under_the_trees_and_the_road_bed_wins() {
    let generated = shared_build();
    let forest_floor = |c: SurfaceClass| {
        matches!(
            c,
            SurfaceClass::ForestConifer | SurfaceClass::ForestDeciduous
        )
    };
    assert!(forest_floor(generated.surfaces.at(250.0, 450.0)));
    assert!(forest_floor(generated.surfaces.at(450.0, 650.0)));
    // outside the forest the ground is no forest floor
    assert!(!forest_floor(generated.surfaces.at(50.0, 450.0)));
    // the road bed and the car park are painted over it
    let (from, to) = road_ends(generated);
    let middle = (from.0.midpoint(to.0), from.1.midpoint(to.1));
    assert!(!forest_floor(generated.surfaces.at(middle.0, middle.1)));
    assert!(!forest_floor(generated.surfaces.at(700.0, 700.0)));
}

/// The floor asks the stand, and the leaf type of its species comes from the tags with the project's own
/// `vegetation-tags.toml`.
#[test]
fn the_floor_of_the_build_follows_the_species_by_the_projects_tags() {
    let (_dir, env, proj, mut p) = setup();
    p.vegetation.bands = vec![BandSetting {
        below_m: 1500.0,
        broadleaved: 0.6,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: std::collections::BTreeMap::new(),
    }];
    let floor = |p: &Project| {
        generate_with(&proj, p, &env.tools(), on(), &quiet)
            .unwrap()
            .surfaces
            .at(250.0, 450.0)
    };
    assert_eq!(floor(&p), SurfaceClass::ForestConifer);
    let own: String = SHIPPED_TAGS
        .lines()
        .filter(|l| l.contains("species = 'piceaabies'"))
        .map(|l| l.replace("leaf = 'needleleaved'", "leaf = 'broadleaved'") + "\n")
        .collect();
    std::fs::write(proj.join("vegetation-tags.toml"), own).unwrap();
    assert_eq!(floor(&p), SurfaceClass::ForestDeciduous);
}

#[test]
fn two_builds_give_the_same_trees() {
    let (_dir, env, proj, p, first) = planted();
    let second = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(first.vegetation, second.vegetation);
    assert_eq!(first.vegetation_heights, second.vegetation_heights);
    assert_eq!(first.vegetation_tilts, second.vegetation_tilts);
    assert_eq!(first.vegetation_report, second.vegetation_report);
}

#[test]
fn the_models_the_install_lacks_are_reported() {
    let generated = shared_build();
    // the fake install has plants.pbo only: the tags of the other three archives name models that are not there
    assert!(
        generated
            .violations
            .iter()
            .any(|v| v.rule == Rule::VegetationModelMissing),
        "{:?}",
        generated.violations
    );
}

#[test]
fn bushes_lean_a_little_and_trees_stand_upright() {
    let generated = shared_build();
    let max = 8.0_f64.to_radians();
    assert!(
        generated
            .vegetation_tilts
            .iter()
            .all(|t| t.angle <= max + 1e-9)
    );
    let leaning = generated
        .vegetation_tilts
        .iter()
        .filter(|t| t.angle > 0.0)
        .count();
    assert!(leaning > 0, "no bush leans");
    // a model of a tree is no bush: the trees of the forest do not lean
    let upright = generated
        .vegetation
        .iter()
        .zip(&generated.vegetation_tilts)
        .filter(|(o, _)| o.model.contains("\\t_"))
        .all(|(_, t)| t.angle == 0.0);
    assert!(upright);
}

#[test]
fn a_tilted_plant_keeps_its_size_and_leans_towards_its_direction() {
    let object = PlacedObject {
        id: None,
        model: "dz\\plants\\bush\\b_x.p3d".to_string(),
        x: 10.0,
        y: 20.0,
        yaw: 0.7,
        scale: 1.2,
    };
    let upright = plant_transform(&object, 5.0, Tilt::default());
    assert_eq!(upright, naves_core::objects::piece_transform(&object, 5.0));
    // leaning to the east (azimuth 90 degrees) by 8 degrees: the up axis points east by sin(8 deg) of its length
    let tilt = Tilt {
        angle: 8.0_f64.to_radians(),
        azimuth: 90.0_f64.to_radians(),
    };
    let t = plant_transform(&object, 5.0, tilt);
    let column = |i: usize| -> [f64; 3] {
        [
            f64::from(t[3 * i]),
            f64::from(t[3 * i + 1]),
            f64::from(t[3 * i + 2]),
        ]
    };
    let length = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>().sqrt();
    for i in 0..3 {
        assert!((length(column(i)) - 1.2).abs() < 1e-5, "column {i}");
    }
    let up = column(1);
    assert!(
        (up[0] - 1.2 * 8.0_f64.to_radians().sin()).abs() < 1e-5,
        "{up:?}"
    );
    assert!(up[2].abs() < 1e-5, "{up:?}");
    assert_eq!(&t[9..], &[10.0, 5.0, 20.0]);
}

// --- the build ------------------------------------------------------------------------------------------------------

#[test]
fn the_report_has_vegetation_measures() {
    let (_dir, env, proj, _p) = setup();
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    let v = report.get("vegetation").expect("a vegetation section");
    assert!(v["trees"].as_u64().unwrap() > 500, "{v}");
    assert!(v["per_km2"].as_f64().unwrap() > 500.0, "{v}");
    let share = v["forest_share"].as_f64().unwrap();
    assert!((0.4..0.9).contains(&share), "forest share {share}");
    assert!(!v["by_fill"].as_object().unwrap().is_empty());
    assert!(!v["by_band"].as_object().unwrap().is_empty());
    let (osm, band) = (
        v["typed_by_osm"].as_f64().unwrap(),
        v["typed_by_band"].as_f64().unwrap(),
    );
    assert!((osm + band - 1.0).abs() < 1e-9);
    for key in [
        "followers_moved",
        "followers_dropped",
        "line_gap_cells",
        "earthwork_cells",
        "cliff_cells",
    ] {
        assert!(v.get(key).is_some(), "{key}");
    }
}

#[test]
fn the_world_file_has_the_trees_after_the_roads() {
    let (_dir, env, proj, _p) = setup();
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let generated = generate_with(
        &proj,
        &Project::load(&proj).unwrap(),
        &env.tools(),
        on(),
        &quiet,
    )
    .unwrap();
    let world = staged_world(&proj);
    let roads = generated.objects.len();
    assert!(roads > 0);
    assert_eq!(world.objects.len(), roads + generated.vegetation.len());
    let (first, last) = world.objects.split_at(roads);
    assert!(first.iter().all(|o| !o.model.contains("plants")));
    assert!(last.iter().all(|o| o.model.starts_with("dz\\plants\\")));
    // numbered from 1 in the order of the file
    for (i, o) in world.objects.iter().enumerate() {
        assert_eq!(o.id, i32::try_from(i + 1).unwrap());
    }
    // the position of a tree is where the stage put it, at its height
    let (object, height) = (
        generated.vegetation.first().unwrap(),
        generated.vegetation_heights.first().unwrap(),
    );
    let written = last.first().unwrap();
    assert!((f64::from(written.transform[9]) - object.x).abs() < 1e-3);
    assert!((written.transform[10] - height).abs() < 1e-3);
    assert!((f64::from(written.transform[11]) - object.y).abs() < 1e-3);
}

#[test]
fn the_world_requires_the_plant_addon_it_uses_and_no_other() {
    let (_dir, env, proj, _p) = setup();
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let config =
        std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    assert!(config.contains("\"DZ_Plants\""), "{config}");
    assert!(!config.contains("DZ_Plants_Bliss"));
    assert!(!config.contains("DZ_Plants_Sakhal"));
    assert!(!config.contains("DZ_Plants_Nasdara"));
}

/// A `proton` like the fake one that says in the binarize log whether the plant models were on the `P:` drive.
const PROTON_THAT_LOOKS_FOR_PLANTS: &str = r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
for d in "$(pwd -P)"/naves/worlds/*/; do
  w="$(basename "$d")"
  printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"
done
{ echo "fake binarize log"
  if [ -f "$(pwd -P)/dz/plants/tree/t_fagussylvatica_1f.p3d" ] || [ -n "$(find "$(pwd -P)/dz/plants" -name '*.p3d' 2>/dev/null | head -n 1)" ]; then echo "plant models on P: yes"; else echo "plant models on P: no"; fi
  if [ -d "$(pwd -P)/dz/structures/roads/Parts" ]; then echo "road models on P: yes"; echo "Road 2 dirs: 4"; else echo "road models on P: no"; echo "Road 2 dirs: 0"; fi
} > "$sandbox/binarize.log"
exit 0"#;

#[test]
fn binarize_gets_the_plant_models_on_its_drive_and_they_are_removed_after() {
    let (_dir, env, proj, _p) = setup();
    env.replace_proton(PROTON_THAT_LOOKS_FOR_PLANTS).unwrap();
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("plant models on P: yes"), "{log}");
    assert!(!proj.join("build/staging/P/dz").exists());
}

// --- our own plant models in a build ---------------------------------------------------------------------------------

/// The archive of the library in the mod of the test world, and its signature.
const LIBRARY_ARCHIVE: [&str; 2] = [
    "addons/naves_plants.pbo",
    "addons/naves_plants.pbo.naves_test.bisign",
];

/// The forest of `p` planted with `models` only, as bushes that lean by up to 8 degrees.
fn plant_forest_with(proj: &Path, p: &mut Project, models: &[&str]) {
    p.fills = vec![naves_core::project::FillSetting {
        id: "forest".to_owned(),
        form: naves_core::project::FillForm::Bush,
        spacing_m: 4.5,
        density_per_ha: 250.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.8, 1.2),
        tilt_deg: 8.0,
        models: models.iter().map(|m| ((*m).to_owned(), 1.0)).collect(),
    }];
    p.save(proj).unwrap();
}

/// The `config.cpp` of the staged world.
fn world_config(proj: &Path) -> String {
    std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap()
}

/// Fails when the last build of `proj` left anything of the library in the mod or in the world's config.
fn assert_no_library(proj: &Path) {
    let addons = proj.join("build/@naves_test/addons");
    let files: Vec<String> = std::fs::read_dir(addons)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("plants"))
        .collect();
    assert_eq!(files, Vec::<String>::new());
    assert!(!world_config(proj).contains("Naves_Plants"));
}

#[test]
fn a_fill_may_name_a_library_model() {
    let (_dir, env, proj, mut p) = setup();
    // in any case and with any separator, as every path of the game
    let name = flat_mugo().to_uppercase().replace('\\', "/");
    plant_forest_with(&proj, &mut p, &[&name]);
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let forest: Vec<&PlacedObject> = g
        .vegetation
        .iter()
        .filter(|o| o.id.as_ref().unwrap().feature.starts_with("forest:"))
        .collect();
    assert!(forest.len() > 100, "{} plants", forest.len());
    assert!(
        forest
            .iter()
            .all(|o| library_model(&o.model).is_some_and(|m| m.path == flat_mugo()))
    );
    // the models of the archives that this install lacks are reported, ours never
    assert_eq!(about_ours(&g), Vec::<&str>::new());
}

/// A `[[fill]]` may write `/` for `\` in the names of its models: the build is the same, also when it has both
/// spellings of a model.
#[test]
fn the_separators_in_a_fill_make_no_difference() {
    const BIRCH: &str = "dz\\plants\\tree\\t_betulapendula_2f.p3d";
    let (_dir, env, proj, mut p) = setup();
    let mut generate = |models: &[(&str, f64)]| {
        plant_forest_with(&proj, &mut p, &[]);
        p.fills[0].models = models.iter().map(|(m, w)| ((*m).to_owned(), *w)).collect();
        let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
        assert!(g.vegetation.len() > 100, "{models:?}");
        g
    };
    let slashes = |model: &str| model.replace('\\', "/");
    let (birch, mugo) = (slashes(BIRCH), slashes(flat_mugo()));
    let mut different = Vec::new();
    for (name, with_slashes, with_backslashes) in [
        ("birch", vec![(birch.as_str(), 1.0)], vec![(BIRCH, 1.0)]),
        ("mugo", vec![(mugo.as_str(), 1.0)], vec![(flat_mugo(), 1.0)]),
        (
            "both spellings",
            vec![(birch.as_str(), 1.0), (BIRCH, 1.0), (flat_mugo(), 1.0)],
            vec![(BIRCH, 2.0), (flat_mugo(), 1.0)],
        ),
    ] {
        let (a, b) = (generate(&with_slashes), generate(&with_backslashes));
        for (what, same) in [
            ("plants", a.vegetation == b.vegetation),
            ("heights", a.vegetation_heights == b.vegetation_heights),
            ("tilts", a.vegetation_tilts == b.vegetation_tilts),
            ("floor", a.surfaces == b.surfaces),
            ("findings", a.violations == b.violations),
        ] {
            if !same {
                different.push(format!("{name}: {what}"));
            }
        }
    }
    assert_eq!(different, Vec::<String>::new());
}

#[test]
fn a_world_with_a_library_plant_ships_the_library() {
    let (_dir, env, proj, mut p) = setup();
    plant_forest_with(&proj, &mut p, &[flat_mugo()]);
    let build = || {
        let out = build_with(&proj, &env.tools(), on(), &quiet).unwrap();
        LIBRARY_ARCHIVE.map(|name| std::fs::read(out.mod_dir.join(name)).unwrap())
    };
    let [archive, signature] = build();
    let pbo = PBO::read(&mut Cursor::new(&archive)).unwrap();
    assert_eq!(pbo.prefix(), Some(LIBRARY_PREFIX));
    let entries: Vec<(String, &[u8])> = pbo
        .entries()
        .map(|(name, bytes)| (name.replace('\\', "/"), bytes))
        .collect();
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    let expected: Vec<&str> = LIBRARY_FILES
        .iter()
        .map(|(name, _)| {
            if *name == "config.cpp" {
                "config.bin"
            } else {
                *name
            }
        })
        .collect();
    assert_eq!(names, expected);
    for ((name, packed), (_, shipped)) in entries.iter().zip(LIBRARY_FILES) {
        if Path::new(name).extension().is_some_and(|e| e == "rvmat") {
            // the packer rapifies the materials, as those of the world
            let read = |bytes: &[u8]| Rvmat::read(&mut Cursor::new(bytes)).unwrap();
            assert_eq!(read(packed), read(shipped), "{name}");
        } else if name == "config.bin" {
            // the addon that the world requires is declared here
            let config = Config::read_rapified(&mut Cursor::new(packed)).unwrap();
            let Some(ConfigEntry::ClassEntry(patches)) = config.root().get("CfgPatches") else {
                panic!("{name} has no CfgPatches");
            };
            let addons: Vec<&str> = patches.entries().map(|(name, _)| name).collect();
            assert_eq!(addons, [LIBRARY_ADDON]);
        } else {
            assert!(packed == shipped, "{name} is not the shipped file");
        }
    }

    // a server with `verifySignatures = 2` knows the one key of the mod
    let read = |path: PathBuf| std::fs::File::open(path).unwrap();
    let key = BIPublicKey::read(&mut read(
        proj.join("build/@naves_test/keys/naves_test.bikey"),
    ))
    .unwrap();
    let sign = BISign::read(&mut Cursor::new(&signature)).unwrap();
    key.verify(&pbo, &sign).unwrap();
    assert!(world_config(&proj).contains("\"Naves_Plants\""));

    assert!(build() == [archive, signature], "a second build differs");
}

#[test]
fn a_library_model_placed_by_hand_ships_the_library_too() {
    let (_dir, env, proj, _p) = setup();
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .add_model(NewModel {
            model: full_mugo().to_uppercase(),
            at: (lat_of(500.0), lon_of(500.0)),
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::Ground,
            earthwork: None,
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    let out = build_with(&proj, &env.tools(), off(), &quiet).unwrap();
    for name in LIBRARY_ARCHIVE {
        assert!(out.mod_dir.join(name).is_file(), "{name}");
    }
    assert!(world_config(&proj).contains("\"Naves_Plants\""));
}

/// The findings of `g` that name a plant of ours.
fn about_ours(g: &Generated) -> Vec<&str> {
    g.violations
        .iter()
        .map(|v| v.message.as_str())
        .filter(|m| m.to_lowercase().contains("mugo") || m.contains("naves\\"))
        .collect()
}

/// Our plants come with the program, but without those of the game a map gets none at all, not a forest of ours alone;
/// a build stops.
#[test]
fn without_the_games_plants_none_of_ours_are_planted() {
    let (_dir, env, proj, mut p) = setup();
    plant_forest_with(&proj, &mut p, &[flat_mugo()]);
    let ours = |g: &Generated| {
        let mut plants = g.vegetation.iter();
        plants.any(|o| library_model(&o.model).is_some())
    };
    assert!(ours(
        &generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap()
    ));
    std::fs::remove_file(env.server.join("addons/plants.pbo")).unwrap();
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(g.vegetation, []);
    assert!(
        g.warnings
            .iter()
            .any(|w| w.contains("left out") && w.contains("plants.pbo")),
        "{:?}",
        g.warnings
    );
    assert_eq!(about_ours(&g), Vec::<&str>::new());
    let error = build_with(&proj, &env.tools(), on(), &quiet).unwrap_err();
    assert!(matches!(error, BuildError::NoPlants(_)), "{error}");
}

/// A plant that the user replaced with one of ours stays at a density of 0, and needs nothing of the game: it stands
/// there as it does with the game's archive, its lean included, and its archive is shipped.
#[test]
fn a_tree_replaced_with_ours_needs_no_plants_of_the_game_at_a_density_of_0() {
    let (_dir, env, proj, mut p) = setup();
    let planted = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let (bush, _) = planted
        .vegetation
        .iter()
        .zip(&planted.vegetation_tilts)
        .find(|(o, tilt)| o.id.is_some() && tilt.angle > 0.01)
        .expect("a bush that leans");
    let frame = read_source(&proj, &p).unwrap().frame;
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: bush.id.clone().unwrap(),
            generated_model: bush.model.clone(),
            generated_at: frame.to_geo(bush.x, bush.y).unwrap(),
            generated_yaw_deg: bush.yaw.to_degrees(),
            edit: ObjectAction::Replaced {
                model: flat_mugo().to_owned(),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    // a fill that names one is no finding either
    plant_forest_with(&proj, &mut p, &[flat_mugo()]);
    p.vegetation.density = 0.0;
    p.save(&proj).unwrap();
    let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    std::fs::remove_file(env.server.join("addons/plants.pbo")).unwrap();
    let without = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let models: Vec<&str> = without
        .vegetation
        .iter()
        .map(|o| o.model.as_str())
        .collect();
    assert_eq!(models, [flat_mugo()]);
    assert_eq!(without.vegetation, with.vegetation);
    assert_eq!(without.vegetation_heights, with.vegetation_heights);
    assert_eq!(without.vegetation_tilts, with.vegetation_tilts);
    assert_eq!(about_ours(&without), Vec::<&str>::new());
    let out = build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    for name in LIBRARY_ARCHIVE {
        assert!(out.mod_dir.join(name).is_file(), "{name}");
    }
}

#[test]
fn a_world_without_one_has_no_second_archive() {
    let (_dir, env, proj, _p) = setup();
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    assert_no_library(&proj);
}

#[test]
fn a_rebuild_without_library_plants_removes_the_archive() {
    let (_dir, env, proj, mut p) = setup();
    plant_forest_with(&proj, &mut p, &[flat_mugo()]);
    let out = build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    assert!(out.mod_dir.join("addons/naves_plants.pbo").is_file());
    plant_forest_with(&proj, &mut p, &["dz\\plants\\tree\\b_piceaabies_1f.p3d"]);
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    assert_no_library(&proj);
}

/// A `proton` like the fake one that says in the binarize log whether the files of the library were on the `P:` drive.
const PROTON_THAT_LOOKS_FOR_THE_LIBRARY: &str = r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
printf 'OPRW\040\000\000\000' > "$sandbox/out/test.wrp"
{ printf '%s\n' "$4"
  (cd naves/plants && find . -type f | LC_ALL=C sort)
  echo "Road 2 dirs: 4"
} > "$sandbox/binarize.log"
exit 0"#;

#[test]
fn binarize_finds_the_library_on_its_drive() {
    let (_dir, env, proj, mut p) = setup();
    plant_forest_with(&proj, &mut p, &[flat_mugo()]);
    env.replace_proton(PROTON_THAT_LOOKS_FOR_THE_LIBRARY)
        .unwrap();
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    for (name, _) in LIBRARY_FILES {
        assert!(log.contains(&format!("./{name}\n")), "{name}: {log}");
    }
    // what binarize converts is the folder of the world: the library is only looked at, not binarized again
    let command = log.lines().next().unwrap();
    assert!(
        command.contains(" P:\\naves\\worlds\\test Z:\\out"),
        "{command}"
    );
}

/// The world `plants` has the archive `naves_plants.pbo` itself.
#[test]
fn a_world_named_like_the_library_cannot_use_it() {
    let (_dir, env, proj, mut p) = setup();
    p.world = "plants".to_owned();
    plant_forest_with(&proj, &mut p, &["dz\\plants\\tree\\b_piceaabies_1f.p3d"]);
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    plant_forest_with(&proj, &mut p, &[flat_mugo()]);
    let error = build_with(&proj, &env.tools(), on(), &quiet).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("naves_plants.pbo") && text.contains("world"),
        "{text}"
    );
    // the mod of the build before is still there
    assert!(
        proj.join("build/@naves_plants/addons/naves_plants.pbo")
            .is_file()
    );
}

/// The bounding centre of a library model, from the file that the program ships.
fn library_centre(model: &str) -> [f32; 3] {
    let name = model
        .strip_prefix("naves\\plants\\")
        .unwrap()
        .replace('\\', "/");
    let (_, bytes) = LIBRARY_FILES.iter().find(|(own, _)| *own == name).unwrap();
    bounding_centre(bytes).unwrap()
}

/// On the test map with a rise of `slope` towards the east, every plant of the library has its foot, `position - M *
/// centre`, at its place, on the ground less the sink for the slope that it does not follow.
fn assert_library_feet_on_the_ground(slope: f64) {
    let (_dir, env, proj, mut p) = setup_with(Opts {
        slope,
        ..Opts::default()
    });
    plant_forest_with(&proj, &mut p, &[flat_mugo(), full_mugo()]);
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let written = staged_world(&proj)
        .objects
        .split_off(generated.objects.len());
    assert_eq!(written.len(), generated.vegetation.len());
    for (path, share, height) in [(flat_mugo(), 1.0, 0.35), (full_mugo(), 0.5, 1.1)] {
        let centre = library_centre(path);
        assert!((centre[1] - height).abs() < 0.05, "{path}: {centre:?}");
        let plants = generated
            .vegetation
            .iter()
            .zip(&generated.vegetation_tilts)
            .zip(&written)
            .filter(|((object, _), _)| object.model == path);
        let (mut seen, mut leaning, mut scaled) = (0, 0, 0);
        for ((object, tilt), written) in plants {
            assert_eq!(written.model, path);
            let m = written.transform;
            let foot: [f64; 3] = std::array::from_fn(|row| {
                let turned: f32 = (0..3).map(|axis| m[3 * axis + row] * centre[axis]).sum();
                f64::from(m[9 + row] - turned)
            });
            let ground = generated.heightmap.sample(object.x, object.y);
            let rise = f64::from(ground.dz_dx.hypot(ground.dz_dy));
            let left = rise - (share * rise.atan()).tan();
            let want =
                generated.heightmap.sample_game(object.x, object.y) - left * SINK_PER_SLOPE_M;
            assert!((foot[0] - object.x).abs() < 0.01, "{object:?}: {foot:?}");
            assert!((foot[2] - object.y).abs() < 0.01, "{object:?}: {foot:?}");
            assert!(
                (foot[1] - want).abs() < 0.01,
                "{object:?}: {foot:?}, {want}"
            );
            seen += 1;
            leaning += usize::from(tilt.angle > 0.05);
            scaled += usize::from((object.scale - 1.0).abs() > 0.1);
        }
        assert!(
            seen > 50 && leaning > 20 && scaled > 20,
            "{path}: {seen} plants, {leaning} lean, {scaled} scaled"
        );
    }
}

#[test]
fn a_library_plant_stands_with_its_foot_on_level_ground() {
    assert_library_feet_on_the_ground(0.0);
}

#[test]
fn a_library_plant_stands_with_its_foot_on_a_slope() {
    assert_library_feet_on_the_ground(0.2);
}

/// Outside the dwarf-pine belt of a temperate map no model of ours grows unless something names it.
#[test]
fn no_marked_model_grows_by_itself() {
    for climate in [Climate::Temperate, Climate::Cold, Climate::Dry] {
        // the lowland, and a slope through the tree line and the belt of the climate
        let through_the_belt = match climate {
            Climate::Temperate => (0.6, 1400.0),
            Climate::Cold => (0.28, 800.0),
            Climate::Dry => (0.5, 800.0),
        };
        for (slope, base_m) in [(0.0, FLAT_M), through_the_belt] {
            let (_dir, env, proj, p) = setup_with(Opts {
                slope,
                base_m,
                climate,
                nasdara: true,
                extras: Extras::Typed,
                ..Opts::default()
            });
            let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
            assert!(g.vegetation.len() > 500, "{climate:?} {base_m}");
            let (belt, others): (Vec<&PlacedObject>, Vec<&PlacedObject>) = g
                .vegetation
                .iter()
                .partition(|o| o.id.as_ref().unwrap().feature.starts_with("dwarf_pine"));
            let ours = |plants: &[&PlacedObject]| {
                plants
                    .iter()
                    .filter(|o| library_model(&o.model).is_some())
                    .count()
            };
            assert_eq!(ours(&others), 0, "{climate:?} {base_m}");
            assert_eq!(belt.is_empty(), slope == 0.0, "{climate:?} {base_m}");
            let has_ours = climate == Climate::Temperate && !belt.is_empty();
            assert_eq!(ours(&belt) > 0, has_ours, "{climate:?} {base_m}");
        }
    }
}

// --- the stage off --------------------------------------------------------------------------------------------------

/// A hash (FNV-1a, 64 bit) of what the build with the stage off decides on the synthetic project: every object
/// with its height, the ground class of every cell, the heights of the terrain and the top-level keys of
/// `report.json`.
///
/// Numbers are rounded before they are hashed (positions and heights to whole millimetres, yaw and scale to 1e-6),
/// so that the last bit of a sine or an arctangent, which differs between the maths libraries of the platforms, does
/// not change the value. A class counts by its index.
///
/// `OFF_DIGEST` was made by this function on the commit before the vegetation stage existed (0ff7d3b4), in a
/// temporary worktree, with the same project. After the vegetation code is merged the digest is renewed together
/// with any change that is meant to alter the build: run `with_vegetation_off_the_build_is_unchanged`, take the value
/// from its failure message and put it into `OFF_DIGEST`. The other guarantees that the stage is off stay as they are:
/// no `vegetation` key in `report.json` and no tree among the objects.
fn off_digest(generated: &Generated, report: &serde_json::Value) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    let mut number = |v: f64, per_unit: f64| {
        eat(&((v * per_unit).round() as i64).to_le_bytes());
    };
    // `number` borrows `eat`, which borrows `hash`: everything is hashed through it
    for (object, height) in generated.objects.iter().zip(&generated.heights) {
        for byte in object.model.bytes() {
            number(f64::from(byte), 1.0);
        }
        number(object.x, 1000.0);
        number(object.y, 1000.0);
        number(object.yaw, 1e6);
        number(object.scale, 1e6);
        number(f64::from(*height), 1000.0);
    }
    let surfaces = &generated.surfaces;
    for row in 0..surfaces.size {
        for col in 0..surfaces.size {
            let at = (
                (f64::from(col) + 0.5) * surfaces.cell_m,
                (f64::from(row) + 0.5) * surfaces.cell_m,
            );
            number(f64::from(surfaces.at(at.0, at.1) as u8), 1.0);
        }
    }
    for h in &generated.heightmap.h {
        number(f64::from(*h), 1000.0);
    }
    for key in report.as_object().unwrap().keys() {
        for byte in key.bytes() {
            number(f64::from(byte), 1.0);
        }
    }
    drop(number);
    hash
}

/// The digest of the build of the synthetic project made without any vegetation code.
const OFF_DIGEST: u64 = 0x46e1_58e3_d35a_e638;

/// The stages of the build behind `OFF_DIGEST`: the digest was taken before the rail stage existed, and a build with that
/// stage has a `rail` section in its report (the keys of the report are part of the digest).
fn digest_stages() -> Stages {
    Stages {
        vegetation: false,
        rail: false,
        ..Stages::NO_PLANTS
    }
}

#[test]
fn with_vegetation_off_the_build_is_unchanged() {
    let (_dir, env, proj, p) = setup();
    // the release has the stage on; off is tested here
    assert!(Stages::default().vegetation);
    let stages = digest_stages();
    let generated = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
    assert_eq!(generated.vegetation.len(), 0);
    assert!(generated.vegetation_report.is_none());
    build_with(&proj, &env.tools(), stages, &quiet).unwrap();
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(report.get("vegetation").is_none(), "{text}");
    let digest = off_digest(&generated, &report);
    assert_eq!(
        digest, OFF_DIGEST,
        "the build with the stage off changed; digest {digest:#018x}"
    );
}

#[test]
fn the_stage_changes_the_ground_and_nothing_else_of_the_build() {
    let (_dir, env, proj, p) = setup();
    let off = generate_with(&proj, &p, &env.tools(), off(), &quiet).unwrap();
    let on = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let forest_floor = |c: SurfaceClass| {
        matches!(
            c,
            SurfaceClass::ForestConifer | SurfaceClass::ForestDeciduous
        )
    };
    assert_ne!(off.surfaces, on.surfaces);
    assert!(forest_floor(on.surfaces.at(250.0, 450.0)));
    assert_eq!(off.heightmap, on.heightmap);
    assert_eq!(off.objects, on.objects);
    assert_eq!(off.heights, on.heights);
}

#[test]
fn with_vegetation_off_no_plant_archive_is_read_and_the_files_have_no_plants() {
    // a server without plants.pbo builds a world with the stage off
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    project(&proj);
    write_rock_archive(&env);
    std::fs::remove_file(env.server.join("addons/plants.pbo")).unwrap();
    build_with(&proj, &env.tools(), Stages::NO_PLANTS, &quiet).unwrap();
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(report.get("vegetation").is_none(), "{text}");
    let generated = generate_with(
        &proj,
        &Project::load(&proj).unwrap(),
        &env.tools(),
        Stages::NO_PLANTS,
        &quiet,
    )
    .unwrap();
    let world = staged_world(&proj);
    assert_eq!(world.objects.len(), generated.objects.len());
    assert!(world.objects.iter().all(|o| !o.model.contains("plants")));
    let config =
        std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    assert!(!config.contains("DZ_Plants"));
    assert!(!env.root.join("cache/catalog/trees.json").exists());
}

#[test]
fn with_vegetation_on_and_no_plants_archive_the_build_says_which() {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let p = project(&proj);
    std::fs::remove_file(env.server.join("addons/plants.pbo")).unwrap();
    let error = build_with(&proj, &env.tools(), on(), &quiet).unwrap_err();
    assert!(error.to_string().contains("plants.pbo"), "{error}");
    // the editor still gets its map
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(generated.vegetation, []);
    assert!(
        generated.warnings.iter().any(|w| w.contains("plants.pbo")),
        "{:?}",
        generated.warnings
    );
}

// --- what is kept free ----------------------------------------------------------------------------------------------

/// The outline of an object of the catalog in map metres (as the build draws it).
fn outline_of(object: &PlacedObject) -> Vec<(f64, f64)> {
    let (sin, cos) = object.yaw.sin_cos();
    synthetic_catalog()
        .footprint(&object.model)
        .unwrap()
        .iter()
        .map(|&(x, y)| {
            (
                object.x + object.scale * (x * sin + y * cos),
                object.y + object.scale * (x * cos - y * sin),
            )
        })
        .collect()
}

fn inside(ring: &[(f64, f64)], at: (f64, f64)) -> bool {
    let mut odd = false;
    for (i, &(x1, y1)) in ring.iter().enumerate() {
        let (x2, y2) = *ring.get((i + 1) % ring.len()).unwrap();
        if (y1 > at.1) != (y2 > at.1) && at.0 < (x2 - x1) * (at.1 - y1) / (y2 - y1) + x1 {
            odd = !odd;
        }
    }
    odd
}

fn trees_in(generated: &Generated, ring: &[(f64, f64)]) -> usize {
    generated
        .vegetation
        .iter()
        .filter(|o| inside(ring, (o.x, o.y)))
        .count()
}

#[test]
fn a_moved_road_piece_and_an_orphan_object_keep_trees_off() {
    let dense = Opts {
        density: 4.0,
        ..Opts::default()
    };
    let (_dir, env, proj, p) = setup_with(dense);
    let control = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let frame = read_source(&proj, &p).unwrap().frame;
    let piece = control.objects.get(10).unwrap().clone();
    let id = piece.id.clone().unwrap();
    assert!(piece.model.contains("parts"), "{}", piece.model);
    // the piece moves 130 m north into the forest, an edit for an object no build makes lands at (450, 520)
    let to_geo = |x: f64, y: f64| frame.to_geo(x, y).unwrap();
    let moved_at = (piece.x, piece.y + 130.0);
    let orphan_at = (450.0, 520.0);
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: id.clone(),
            generated_model: piece.model.clone(),
            generated_at: to_geo(piece.x, piece.y),
            generated_yaw_deg: piece.yaw.to_degrees(),
            edit: ObjectAction::Moved {
                at: to_geo(moved_at.0, moved_at.1),
                yaw_deg: 90.0,
            },
            by: By::User,
        })
        .unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: ObjectId {
                slot: id.slot + 1000,
                ..id
            },
            generated_model: piece.model.clone(),
            generated_at: to_geo(orphan_at.0 - 50.0, orphan_at.1),
            generated_yaw_deg: 0.0,
            edit: ObjectAction::Moved {
                at: to_geo(orphan_at.0, orphan_at.1),
                yaw_deg: 90.0,
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();

    let edited = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let near =
        |o: &&PlacedObject, at: (f64, f64)| (o.x - at.0).abs() < 1.0 && (o.y - at.1).abs() < 1.0;
    let moved = edited.objects.iter().find(|o| near(o, moved_at)).unwrap();
    let orphan = edited.objects.iter().find(|o| near(o, orphan_at)).unwrap();
    assert!(orphan.id.is_none(), "an orphan has no id");
    for object in [moved, orphan] {
        let ring = outline_of(object);
        // the places were forest with trees before the edit, and have none now
        assert!(
            trees_in(&control, &ring) > 0,
            "the control has no tree there"
        );
        assert_eq!(
            trees_in(&edited, &ring),
            0,
            "a tree stands on {:?}",
            object.id
        );
    }
}

#[test]
fn a_bridge_deck_keeps_trees_off() {
    let (_dir, env, proj, p) = setup_with(Opts {
        density: 4.0,
        bridge: true,
        ..Opts::default()
    });
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let span = generated.spans.first().expect("the road has a bridge");
    let half = span.width / 2.0;
    let (sin, cos) = span.heading.sin_cos();
    let across = (cos * half, -sin * half);
    let [from, to] = span.ports;
    let deck = [
        (from.0 - across.0, from.1 - across.1),
        (to.0 - across.0, to.1 - across.1),
        (to.0 + across.0, to.1 + across.1),
        (from.0 + across.0, from.1 + across.1),
    ];
    assert!(generated.vegetation.len() > 1000);
    assert_eq!(trees_in(&generated, &deck), 0, "a tree stands on the deck");
}

#[test]
fn a_tree_sinks_by_the_slope_times_0_3_m() {
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.2,
        ..Opts::default()
    });
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert!(g.vegetation.len() > 500);
    let mut total = 0.0;
    for (o, h) in g.vegetation.iter().zip(&g.vegetation_heights) {
        let sample = g.heightmap.sample(o.x, o.y);
        let slope = f64::from(sample.dz_dx.hypot(sample.dz_dy));
        let sink = g.heightmap.sample_game(o.x, o.y) - f64::from(*h);
        assert!(
            (sink - 0.3 * slope).abs() < 1e-3,
            "at {:?}: sink {sink}, slope {slope}",
            (o.x, o.y)
        );
        total += sink;
    }
    // the ground rises by 0.2 m per metre: a tree is in it by about 6 cm
    let mean = total / f64::from(u32::try_from(g.vegetation.len()).unwrap());
    assert!((mean - 0.06).abs() < 0.01, "mean sink {mean}");
}

/// A map whose ground rises by almost 60 degrees to the east, with forest and a meadow that the user painted.
fn steep_build() -> Generated {
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 1.7,
        density: 1.0,
        ..Opts::default()
    });
    let mut edits = GroundEdits::default();
    edits
        .add_area(ground_square(
            &p,
            (300.0, 600.0),
            40.0,
            SurfaceClass::Meadow,
        ))
        .unwrap();
    edits.save(&proj).unwrap();
    generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap()
}

/// The slope of the ground at `at` in metres per metre.
fn rise_at(g: &Generated, at: (f64, f64)) -> f64 {
    let sample = g.heightmap.sample(at.0, at.1);
    f64::from(sample.dz_dx.hypot(sample.dz_dy))
}

#[test]
fn the_foot_of_a_tree_is_hidden_on_a_slope_of_almost_60_degrees() {
    let g = steep_build();
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let mut steep = 0;
    for (o, height) in g.vegetation.iter().zip(&g.vegetation_heights) {
        if tags.get(&o.model).is_none_or(|t| t.kind != Kind::Tree) || rise_at(&g, (o.x, o.y)) < 1.6
        {
            continue;
        }
        steep += 1;
        // the lowest ground around a trunk of 0.3 m radius (no tree of size 3 stands here)
        let lowest = (0..16)
            .map(|i| f64::from(i) * std::f64::consts::TAU / 16.0)
            .map(|a| {
                g.heightmap
                    .sample_game(o.x + 0.3 * a.cos(), o.y + 0.3 * a.sin())
            })
            .fold(f64::INFINITY, f64::min);
        // (the ground is not quite a plane: a few centimetres)
        assert!(
            f64::from(*height) < lowest + 0.05,
            "{o:?}: {height} over {lowest}"
        );
    }
    assert!(steep > 300, "{steep} trees on the steep ground");
}

#[test]
fn a_cliff_is_rock_under_its_trees() {
    let g = steep_build();
    assert!(g.vegetation_report.as_ref().unwrap().cliff_cells > 100_000);
    // what the user painted stays
    assert_eq!(g.surfaces.at(300.0, 600.0), SurfaceClass::Meadow);
    let on_rock = g
        .vegetation
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("forest:"))
        })
        .filter(|o| g.surfaces.at(o.x, o.y) == SurfaceClass::Rock)
        .count();
    assert!(on_rock > 300, "{on_rock} trees on the rock");
    // no floor of the forest on more than 50 degrees over 12 m
    let cell = g.surfaces.cell_m;
    let height = |x: f64, y: f64| f64::from(g.heightmap.sample(x, y).height);
    for (row, col) in (0..g.surfaces.size).flat_map(|r| (0..g.surfaces.size).map(move |c| (r, c))) {
        let (x, y) = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
        let east = (height(x + 6.0, y) - height(x - 6.0, y)) / 12.0;
        let north = (height(x, y + 6.0) - height(x, y - 6.0)) / 12.0;
        let class = g.surfaces.at(x, y);
        assert!(
            !matches!(
                class,
                SurfaceClass::ForestConifer | SurfaceClass::ForestDeciduous
            ) || east.hypot(north).atan().to_degrees() <= 50.0,
            "forest floor on a cliff at {x} {y}"
        );
    }
}

#[test]
fn a_moved_and_a_deleted_tree_stay_so_after_a_rebuild() {
    let (_dir, env, proj, p, control) = planted();
    let frame = read_source(&proj, &p).unwrap().frame;
    let to_geo = |x: f64, y: f64| frame.to_geo(x, y).unwrap();
    let moved = control.vegetation.get(3).unwrap().clone();
    let deleted = control.vegetation.get(7).unwrap().clone();
    let moved_to = (moved.x + 20.0, moved.y);
    let mut edits = ObjectEdits::load(&proj).unwrap();
    for (tree, action) in [
        (
            &moved,
            ObjectAction::Moved {
                at: to_geo(moved_to.0, moved_to.1),
                yaw_deg: 90.0,
            },
        ),
        (&deleted, ObjectAction::Deleted),
    ] {
        edits
            .set_object_edit(NewObjectEdit {
                object: tree.id.clone().unwrap(),
                generated_model: tree.model.clone(),
                generated_at: to_geo(tree.x, tree.y),
                generated_yaw_deg: tree.yaw.to_degrees(),
                edit: action,
                by: By::User,
            })
            .unwrap();
    }
    edits.save(&proj).unwrap();

    let edited = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(edited.vegetation.len(), control.vegetation.len() - 1);
    assert_eq!(edited.vegetation.len(), edited.vegetation_heights.len());
    assert_eq!(edited.vegetation.len(), edited.vegetation_tilts.len());
    let at = |id: &Option<ObjectId>| edited.vegetation.iter().find(|t| &t.id == id);
    let new = at(&moved.id).unwrap();
    assert!((new.x - moved_to.0).abs() < 0.01 && (new.y - moved_to.1).abs() < 0.01);
    assert!(at(&deleted.id).is_none());
    // they were taken by id, not left behind as objects of their own
    assert!(edited.vegetation.iter().all(|t| t.id.is_some()));
}

/// A marked model (the belt's own plants, plant models design 5.6) is out of the automatic choice and still known where
/// something names it: a tree edit that puts a marked bush in place of a bush keeps its lean.
#[test]
fn a_marked_model_is_planted_by_name_only() {
    let (_dir, env, proj, p, control) = planted();
    let leans = |t: &Tilt| t.angle > 0.0;
    let (bush, _) = control
        .vegetation
        .iter()
        .zip(&control.vegetation_tilts)
        .find(|(_, t)| leans(t))
        .unwrap();
    let marked = bush.model.to_lowercase();
    let own: String = SHIPPED_TAGS
        .lines()
        .filter(|l| l.starts_with(&format!("'{marked}'")))
        .map(|l| l.replace(" }", ", belt = true }") + "\n")
        .collect();
    std::fs::write(proj.join("vegetation-tags.toml"), own).unwrap();
    let build = || generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let without = build();
    let uses = |o: &PlacedObject| o.model.to_lowercase() == marked;
    assert!(!without.vegetation.iter().any(uses), "{marked} is planted");

    let (tree, tilt) = without
        .vegetation
        .iter()
        .zip(&without.vegetation_tilts)
        .find(|(_, t)| leans(t))
        .unwrap();
    let frame = read_source(&proj, &p).unwrap().frame;
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: tree.id.clone().unwrap(),
            generated_model: tree.model.clone(),
            generated_at: frame.to_geo(tree.x, tree.y).unwrap(),
            generated_yaw_deg: tree.yaw.to_degrees(),
            edit: ObjectAction::Replaced {
                model: marked.clone(),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    let edited = build();
    let (_, kept) = edited
        .vegetation
        .iter()
        .zip(&edited.vegetation_tilts)
        .find(|(o, _)| uses(o))
        .unwrap();
    assert_eq!(kept, tilt);
}

// --- the final review: the stage on, through the pipeline ------------------------------------------------------------

/// A ground edit of `class` over the square of half side `half` around the map point `(x, y)`.
fn ground_square(p: &Project, (x, y): (f64, f64), half: f64, class: SurfaceClass) -> NewGroundArea {
    let geo = MapGeo::new(p).unwrap();
    let corner = |dx: f64, dy: f64| geo.to_geo(x + dx, y + dy).unwrap();
    NewGroundArea {
        ring: vec![
            corner(-half, -half),
            corner(half, -half),
            corner(half, half),
            corner(-half, half),
        ],
        class: Some(ClassSet::Class(class)),
        edge_m: None,
        by: By::User,
    }
}

fn trees_within(generated: &Generated, (x, y): (f64, f64), half: f64) -> usize {
    generated
        .vegetation
        .iter()
        .filter(|o| (o.x - x).abs() < half && (o.y - y).abs() < half)
        .count()
}

#[test]
fn a_ground_edit_to_meadow_keeps_the_forest_off_it() {
    let (_dir, env, proj, p) = setup();
    let control = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let spot = (300.0, 600.0);
    assert!(trees_within(&control, spot, 50.0) > 50, "forest there");

    let mut edits = GroundEdits::default();
    edits
        .add_area(ground_square(&p, spot, 60.0, SurfaceClass::Meadow))
        .unwrap();
    edits.save(&proj).unwrap();
    let edited = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(edited.surfaces.at(spot.0, spot.1), SurfaceClass::Meadow);
    // the hedge of the forest's soft edge (design 9.9) reaches onto meadow ground by 16 m real, so only the middle
    // of the meadow stays free of plants
    let reach = 16.0 * p.scale.horizontal;
    assert_eq!(
        trees_within(&edited, spot, 56.0 - reach - 1.0),
        0,
        "trees stand on the meadow the user painted"
    );
    // and the hedge does grow onto the meadow's rim
    assert!(
        trees_within(&edited, spot, 56.0) > 0,
        "no hedge on the meadow's rim"
    );
    // the forest around it is still there
    assert!(trees_within(&edited, (300.0, 800.0), 50.0) > 50);
}

#[test]
fn a_road_cut_through_forest_turns_its_steep_cells_to_rock() {
    // the ground rises by 0.9 m per metre (42 degrees) towards the east; the road runs along it, so it is cut
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.9,
        ..Opts::default()
    });
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let earthwork = g.vegetation_report.as_ref().unwrap().earthwork_cells;
    assert!(earthwork > 1000, "the build moved no ground ({earthwork})");
    // inside the forest, away from its edge (the cells beyond 120 m from the forest's border are forest floor
    // where the ground was not moved)
    let size = g.surfaces.size;
    let cell = g.surfaces.cell_m;
    let mut rock = 0;
    let mut floor = 0;
    for row in 0..size {
        for col in 0..size {
            let (x, y) = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
            if !((150.0..850.0).contains(&x) && (150.0..850.0).contains(&y)) {
                continue;
            }
            match g.surfaces.at(x, y) {
                SurfaceClass::Rock => rock += 1,
                SurfaceClass::ForestConifer | SurfaceClass::ForestDeciduous => floor += 1,
                _ => {}
            }
        }
    }
    assert!(floor > 0, "no forest floor in the forest");
    assert!(
        rock > 0,
        "the steep cells the build moved are no rock in the forest"
    );
}

/// The objects of the fills named `name` (a prefix of the feature), by id, with their places.
fn of_fill(generated: &Generated, name: &str) -> std::collections::BTreeMap<String, (f64, f64)> {
    generated
        .vegetation
        .iter()
        .filter_map(|o| {
            let id = o.id.as_ref()?;
            id.feature
                .starts_with(name)
                .then(|| (format!("{}/{}", id.feature, id.slot), (o.x, o.y)))
        })
        .collect()
}

#[test]
fn an_unrelated_edit_leaves_the_corridor_scrub_and_the_tree_groups_as_they_were() {
    let furniture = Opts {
        extras: Extras::Furniture,
        ..Opts::default()
    };
    let (_d1, env1, proj1, p1) = setup_with(furniture);
    let before = generate_with(&proj1, &p1, &env1.tools(), on(), &quiet).unwrap();
    let (_d2, env2, proj2, p2) = setup_with(Opts {
        extras: Extras::FurnitureAndUnrelated,
        ..furniture
    });
    let after = generate_with(&proj2, &p2, &env2.tools(), on(), &quiet).unwrap();
    for name in ["corridor_scrub", "tree_group"] {
        let (a, b) = (of_fill(&before, name), of_fill(&after, name));
        assert!(!a.is_empty(), "no {name} before");
        for (id, at) in &a {
            assert_eq!(b.get(id), Some(at), "{name} {id} changed or went");
        }
    }
}

#[test]
fn a_fill_model_the_install_lacks_is_dropped_and_reported() {
    const GAME: &str = "dz\\plants\\tree\\t_piceaabies_1f.p3d";
    const MOD: &str = "dz\\mymod\\t_oak.p3d";
    let (_dir, env, proj, mut p) = setup();
    p.fills.push(naves_core::project::FillSetting {
        id: "forest".to_owned(),
        form: naves_core::project::FillForm::Tree,
        spacing_m: 4.5,
        density_per_ha: 250.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: [(GAME.to_owned(), 1.0), (MOD.to_owned(), 3.0)]
            .into_iter()
            .collect(),
    });
    p.save(&proj).unwrap();
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let forest: Vec<&PlacedObject> = g
        .vegetation
        .iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("forest:"))
        })
        .collect();
    assert!(forest.len() > 100, "{} forest trees", forest.len());
    assert!(
        forest.iter().all(|o| o.model.eq_ignore_ascii_case(GAME)),
        "a model that is not in the plant archives reached the world"
    );
    assert!(
        g.violations
            .iter()
            .any(|v| v.rule == Rule::VegetationModelMissing && v.message.contains("t_oak")),
        "{:?}",
        g.violations
    );
}

/// `[vegetation] density = 0` is how a map gets no plants: not those of rows, hedges and single trees either.
#[test]
fn a_density_of_0_plants_nothing() {
    let (_dir, env, proj, p) = setup_with(Opts {
        density: 0.0,
        extras: Extras::Typed,
        ..Opts::default()
    });
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(g.vegetation, []);
}

/// Without plants no hedge or row follows a line or loses a part, so nothing is counted and no finding is made.
#[test]
fn a_density_of_0_counts_no_followers() {
    let followers = |density: f64| {
        let (_dir, env, proj, p) = setup_with(Opts {
            density,
            extras: Extras::RailCorner,
            ..Opts::default()
        });
        let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
        let report = g.vegetation_report.unwrap();
        (report.followers_moved, report.followers_dropped)
    };
    assert_ne!(followers(1.0), (0, 0));
    assert_eq!(followers(0.0), (0, 0));
}

#[test]
fn the_report_counts_the_plants_as_they_stand_after_the_edits() {
    let (_dir, env, proj, p) = setup_with(Opts {
        extras: Extras::Typed,
        ..Opts::default()
    });
    let control = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    // delete some trees, so that the lists before and after the edits differ
    let frame = read_source(&proj, &p).unwrap().frame;
    let mut edits = ObjectEdits::load(&proj).unwrap();
    let in_forest = |o: &&PlacedObject| o.id.as_ref().unwrap().feature.starts_with("forest:");
    // most of the forest's trees, so that the share of the typed ones moves
    let forest_trees = control.vegetation.iter().filter(in_forest).count();
    let deleted = forest_trees * 7 / 10;
    for tree in control.vegetation.iter().filter(in_forest).take(deleted) {
        edits
            .set_object_edit(NewObjectEdit {
                object: tree.id.clone().unwrap(),
                generated_model: tree.model.clone(),
                generated_at: frame.to_geo(tree.x, tree.y).unwrap(),
                generated_yaw_deg: tree.yaw.to_degrees(),
                edit: ObjectAction::Deleted,
                by: By::User,
            })
            .unwrap();
    }
    edits.save(&proj).unwrap();
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = g.vegetation_report.as_ref().unwrap();
    assert_eq!(g.vegetation.len(), control.vegetation.len() - deleted);
    assert_eq!(report.trees, g.vegetation.len());
    // every plant is in exactly one band and one fill, as it stands after the edits
    assert_eq!(report.by_band.values().sum::<usize>(), report.trees);
    assert_eq!(report.by_fill.values().sum::<usize>(), report.trees);
    // by the preset, not by the species suffix of a row or a single tree
    assert!(
        report.by_fill.keys().all(|k| !k.contains('/')),
        "{:?}",
        report.by_fill
    );
    assert!(report.by_fill.contains_key("hedge"), "{:?}", report.by_fill);
    assert!(
        report.by_fill.contains_key("tree_row"),
        "{:?}",
        report.by_fill
    );
    // the share of the forest's plants (the forest, its edge and undergrowth, the groups) that stand where OSM
    // gave the forest a leaf type: the park and the row in or beside it do not count, nor the hedge of the soft edge
    // (design 9.9) outside the forest
    let forest_plant = |o: &&PlacedObject| {
        let feature = &o.id.as_ref().unwrap().feature;
        ["forest:", "forest_edge:", "undergrowth:", "tree_group/"]
            .iter()
            .any(|f| feature.starts_with(f))
    };
    // The report counts a plant as typed where the leaf raster of the forest says so. The raster is the OSM area
    // (the box FOREST) rasterised in cells of about 1 m, so it reaches at most 3 m beyond the box and covers at least
    // all of it but 1 m at its rim: the report lies between the share of the forest's plants within the box grown by
    // 3 m and that within the box shrunk by 1 m. (The hedge of the soft edge further out has no leaf type, and the
    // ground class cannot stand in for the raster: the forest ground reaches beyond the OSM area.) Measured: the
    // share within the box grown by -1, 0, 1, 2 and 3 m is 0.789, 0.802, 0.813, 0.826 and 0.832 against the report's
    // 0.828, so the raster reaches about 2 m out; the bounds stay at -1 and 3 m because the 2 m is not derived.
    let count = |n: usize| f64::from(u32::try_from(n).unwrap());
    let share_within = |margin: f64| {
        let n = g
            .vegetation
            .iter()
            .filter(forest_plant)
            .filter(|o| {
                (FOREST.0 - margin..FOREST.1 + margin).contains(&o.x)
                    && (FOREST.0 - margin..FOREST.1 + margin).contains(&o.y)
            })
            .count();
        count(n) / count(g.vegetation.len())
    };
    let (least, most) = (share_within(-1.0), share_within(3.0));
    assert!(least > 0.5, "{least}");
    // the fixture tells the counting after the edits from the one before them (the control run's)
    let before = control.vegetation_report.as_ref().unwrap().typed_by_osm;
    assert!(
        (before - most).abs() > 0.02,
        "the edits must move the share: {before} against {most}"
    );
    assert!(
        (least..=most).contains(&report.typed_by_osm),
        "typed_by_osm {} not between {least} and {most}",
        report.typed_by_osm
    );
    assert!((report.typed_by_osm + report.typed_by_band - 1.0).abs() < 1e-9);
}

#[test]
fn the_stage_plants_a_forest_that_ends_in_a_belt_of_dwarf_pines() {
    // about 1770 m at the west edge to 2370 m at the east (the DEM starts 620 m west of the map; 1:1 scale)
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1400.0,
        stand_ins: true,
        ..Opts::default()
    });
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = g.vegetation_report.as_ref().unwrap();
    let belt = |o: &&PlacedObject| o.id.as_ref().unwrap().feature.starts_with("dwarf_pine");
    let belt_n = g.vegetation.iter().filter(belt).count();
    assert!(belt_n > 50, "{belt_n} plants in the belt");
    assert!(
        g.vegetation.iter().filter(|o| !belt(o)).count() > 100,
        "the forest below the tree line has trees"
    );
    assert!(
        report.by_fill.contains_key("dwarf_pine"),
        "{:?}",
        report.by_fill
    );
    // no plant above the last band, and the tree-line check finds nothing
    assert!(
        report.by_band.contains_key("below_2300m"),
        "{:?}",
        report.by_band
    );
    assert!(
        !report.by_band.contains_key("above"),
        "{:?}",
        report.by_band
    );
    assert!(
        !g.violations
            .iter()
            .any(|v| v.rule == Rule::TreeAboveTreeLine),
        "{:?}",
        g.violations
    );
    // the belt is bushes and a few small trees: the models are the game's
    assert!(
        g.vegetation
            .iter()
            .all(|o| o.model.starts_with("dz\\plants\\"))
    );
    // the same build twice gives the same plants
    let again = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(g.vegetation, again.vegetation);
}

/// The plants of a build, split into the dwarf-pine fill's and the rest.
fn belt_of(g: &Generated) -> Vec<&PlacedObject> {
    g.vegetation
        .iter()
        .filter(|o| o.id.as_ref().unwrap().feature.starts_with("dwarf_pine"))
        .collect()
}

/// One build of the stage at `opts`: its plants and the checks of the tree line.
fn profile_build(opts: Opts) -> (tempfile::TempDir, Generated) {
    let (dir, env, proj, p) = setup_with(opts);
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let again = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(g.vegetation, again.vegetation, "the same build twice");
    assert!(
        !g.violations
            .iter()
            .any(|v| v.rule == Rule::TreeAboveTreeLine),
        "{:?}",
        g.violations
    );
    (dir, g)
}

#[test]
fn the_stage_builds_the_alpine_tree_line_with_the_stand_ins() {
    // about 1770 m at the west edge to 2370 m at the east: the forest, the belt and a thicket in it
    let (_dir, g) = profile_build(Opts {
        slope: 0.6,
        base_m: 1400.0,
        nasdara: true,
        stand_ins: true,
        ..Opts::default()
    });
    let belt = belt_of(&g);
    assert!(belt.len() > 100, "{} plants in the belt", belt.len());
    assert!(
        belt.iter().any(|o| o
            .id
            .as_ref()
            .unwrap()
            .feature
            .starts_with("dwarf_pine/thicket")),
        "the belt has thickets"
    );
    // the belt is the spruce bushes and the small Scots pines; the Nasdara pine stays out even though the install has it
    assert!(
        belt.iter()
            .all(|o| !o.model.to_lowercase().contains("brutia"))
    );
    assert!(belt.iter().any(|o| o.model.contains("b_piceaabies")));
    // the spruce bushes of a thicket are larger than those of a patch (design 9.7); the small trees of the Kampfzone
    // are `t_piceaabies` and keep their own scale
    let bush_scale = |thicket: bool| -> Vec<f64> {
        belt.iter()
            .filter(|o| o.model.contains("b_piceaabies"))
            .filter(|o| {
                o.id.as_ref()
                    .unwrap()
                    .feature
                    .starts_with("dwarf_pine/thicket")
                    == thicket
            })
            .map(|o| o.scale)
            .collect()
    };
    let (closed, open) = (bush_scale(true), bush_scale(false));
    assert!(!closed.is_empty() && !open.is_empty());
    assert!(
        closed.iter().all(|s| (1.39..1.81).contains(s)),
        "{closed:?}"
    );
    assert!(open.iter().all(|s| (0.89..1.11).contains(s)), "{open:?}");
    // the archive is there: nothing is said about it
    assert!(
        g.violations
            .iter()
            .all(|v| !v.message.contains("plants_takistan")),
        "{:?}",
        g.violations
    );
}

/// The project of the alpine tree line: about 1770 m at the west edge to 2370 m at the east.
fn setup_alpine() -> (tempfile::TempDir, FakeEnv, PathBuf, Project) {
    setup_with(Opts {
        slope: 0.6,
        base_m: 1400.0,
        ..Opts::default()
    })
}

/// The size class of `o` among the plants of the belt ([`LIBRARY`]: the flat one, the full-grown one).
fn mugo_size(o: &PlacedObject) -> Option<usize> {
    LIBRARY
        .iter()
        .position(|model| model.path == o.model)
        .map(|i| i + 1)
}

#[test]
fn the_stage_plants_the_alpine_belt_with_our_own_models() {
    let (_dir, env, proj, p) = setup_alpine();
    let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let again = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(g.vegetation, again.vegetation, "the same build twice");
    assert!(
        !g.violations
            .iter()
            .any(|v| v.rule == Rule::TreeAboveTreeLine),
        "{:?}",
        g.violations
    );
    let belt = belt_of(&g);
    let fill = |o: &PlacedObject| o.id.as_ref().unwrap().feature.clone();
    for preset in ["dwarf_pine/thicket", "dwarf_pine/patch"] {
        let (plants, others): (Vec<&PlacedObject>, Vec<&PlacedObject>) = belt
            .iter()
            .filter(|o| fill(o).starts_with(preset))
            .partition(|o| mugo_size(o).is_some());
        // the few others are the small trees of the Kampfzone, the lowest 100 m of the belt (the tree line wanders by
        // up to 80 m): no spruce bush, and no small pine as a stand-in higher up
        assert!(others.len() * 10 < plants.len(), "{preset}: {others:?}");
        for o in others {
            assert!(o.model.contains("\\t_"), "{preset}: {o:?}");
            let height = g.heightmap.sample_game(o.x, o.y);
            assert!(height < 2180.0, "{preset}: {o:?} at {height} m");
        }
        assert!(plants.len() > 100, "{} plants of {preset}", plants.len());
        assert!(plants.iter().all(|o| (0.85..=1.15).contains(&o.scale)));
        // full-grown at the foot of the belt, flat at its top
        let mean_x = |size: usize| {
            let xs: Vec<f64> = plants
                .iter()
                .filter(|o| mugo_size(o) == Some(size))
                .map(|o| o.x)
                .collect();
            assert!(xs.len() > 10, "size {size}");
            xs.iter().sum::<f64>() / f64::from(u32::try_from(xs.len()).unwrap())
        };
        assert!(mean_x(1) > mean_x(2) + 50.0, "{preset}");
    }
    assert!(belt.iter().all(|o| !o.model.contains("b_piceaabies")));
    // our models are nowhere else
    assert!(
        g.vegetation
            .iter()
            .filter(|o| mugo_size(o).is_some())
            .all(|o| fill(o).starts_with("dwarf_pine"))
    );
}

/// The belt takes both of our models or neither: with one line of the project's tag file replaced, the whole belt has
/// the game's plants and the world gets no second archive.
#[test]
fn one_model_taken_out_of_the_tags_leaves_the_whole_belt_to_the_game() {
    let (_dir, env, proj, p) = setup_alpine();
    // as the manual says (an empty climate), and with the mark `belt` taken away
    for (model, size) in [(flat_mugo(), 1), (full_mugo(), 2)] {
        for (climate, belt) in [("[]", true), ("['temperate']", false)] {
            let line = format!(
                "'{model}' = {{ species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = {size}, \
                 stand = 'solitary', climate = {climate}, belt = {belt} }}\n"
            );
            std::fs::write(proj.join("vegetation-tags.toml"), &line).unwrap();
            let g = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
            let plants = belt_of(&g);
            assert!(plants.len() > 100, "{line}: {} plants", plants.len());
            // the stand-ins in the thickets and in the patches
            for preset in ["dwarf_pine/thicket", "dwarf_pine/patch"] {
                assert!(
                    plants.iter().any(|o| {
                        o.id.as_ref().unwrap().feature.starts_with(preset)
                            && o.model.contains("b_piceaabies")
                    }),
                    "{line}: {preset}"
                );
            }
            let ours: Vec<&PlacedObject> = g
                .vegetation
                .iter()
                .filter(|o| library_model(&o.model).is_some())
                .collect();
            assert_eq!(ours, Vec::<&PlacedObject>::new(), "{line}");
            build_with(&proj, &env.tools(), on(), &quiet).unwrap();
            assert_no_library(&proj);
        }
    }
}

#[test]
fn a_belt_fill_whose_models_are_all_missing_gets_the_belts_plants() {
    const GAME: &str = "dz\\plants\\tree\\b_piceaabies_1f.p3d";
    let (_dir, env, proj, mut p) = setup_alpine();
    let mut build = |model: &str| {
        p.fills = vec![naves_core::project::FillSetting {
            id: "dwarf_pine".to_owned(),
            form: naves_core::project::FillForm::Bush,
            spacing_m: 2.5,
            density_per_ha: 400.0,
            max_slope_deg: 45.0,
            half_density_from_deg: 35.0,
            scale: (0.9, 1.1),
            tilt_deg: 8.0,
            models: [(model.to_owned(), 1.0)].into_iter().collect(),
        }];
        p.save(&proj).unwrap();
        generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap()
    };
    // a model that is there is what the belt is planted with
    let named = build(GAME);
    let belt = belt_of(&named);
    assert!(belt.len() > 100, "{} plants", belt.len());
    assert!(belt.iter().all(|o| o.model.eq_ignore_ascii_case(GAME)));
    // one that is not is reported, and the fill counts as one without models
    let missing = build("dz\\mymod\\b_dwarf.p3d");
    assert!(
        missing
            .violations
            .iter()
            .any(|v| v.rule == Rule::VegetationModelMissing && v.message.contains("b_dwarf"))
    );
    let belt = belt_of(&missing);
    assert!(belt.iter().filter(|o| mugo_size(o).is_some()).count() > 100);
    assert!(belt.iter().all(|o| !o.model.contains("b_piceaabies")));
}

#[test]
fn the_stage_builds_the_boreal_tree_line() {
    // a cold map: 1000 m at x = 0 to 1450 m at x = 1000; the tree line is at 1200 m, the belt to 1350 m
    let (_dir, g) = profile_build(Opts {
        slope: 0.28,
        base_m: 800.0,
        climate: Climate::Cold,
        ..Opts::default()
    });
    let belt = belt_of(&g);
    assert!(belt.len() > 30, "{} plants in the belt", belt.len());
    assert!(
        belt.iter().all(|o| !o
            .id
            .as_ref()
            .unwrap()
            .feature
            .starts_with("dwarf_pine/thicket")),
        "a boreal belt is sparse and has no thickets"
    );
    assert!(belt.iter().all(|o| !o.model.contains("pinussylvestris")));
    assert!(
        g.vegetation.len() > belt.len() + 100,
        "the forest below the line"
    );
}

#[test]
fn the_stage_builds_the_dry_tree_line() {
    // a dry map with the Nasdara archive: 1100 m at x = 0 to 1620 m at x = 1000; the line is at 1500 m
    let (_dir, g) = profile_build(Opts {
        slope: 0.5,
        base_m: 800.0,
        climate: Climate::Dry,
        nasdara: true,
        ..Opts::default()
    });
    let belt = belt_of(&g);
    assert!(belt.len() > 30, "{} plants in the belt", belt.len());
    assert!(
        belt.iter().all(|o| !o
            .id
            .as_ref()
            .unwrap()
            .feature
            .starts_with("dwarf_pine/thicket")),
        "scrub in loose patches, no thicket"
    );
    assert!(
        g.vegetation.len() > belt.len() + 100,
        "the woodland below the line"
    );
}

#[test]
fn a_profile_of_the_project_file_changes_the_build() {
    // the same ground and climate, the boreal profile on a temperate map: its belt is 150 m deep
    let ground = Opts {
        slope: 0.6,
        base_m: 1400.0,
        ..Opts::default()
    };
    // (`the_stage_plants_a_forest_that_ends_in_a_belt_of_dwarf_pines` builds this one twice and checks its tree line)
    let (_a, env, proj, p) = setup_with(ground);
    let alpine = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let (_b, boreal) = profile_build(Opts {
        profile: Some(TreeLineProfile::Boreal),
        ..ground
    });
    assert_ne!(alpine.vegetation, boreal.vegetation);
    let report = boreal.vegetation_report.as_ref().unwrap();
    assert!(
        report.by_band.contains_key("below_2150m"),
        "{:?}",
        report.by_band
    );
    assert!(belt_of(&boreal).iter().all(|o| {
        !o.id
            .as_ref()
            .unwrap()
            .feature
            .starts_with("dwarf_pine/thicket")
    }));
}

// --- the railway ---------------------------------------------------------------------------------------------------

/// The distance of `at` from the polyline `line`.
fn from_line(line: &[(f64, f64)], at: &PlacedObject) -> f64 {
    line.windows(2)
        .map(|pair| {
            let [a, b] = pair else { return f64::MAX };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((at.x - a.0) * dx + (at.y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (at.x - a.0 - t * dx).hypot(at.y - a.1 - t * dy)
        })
        .fold(f64::MAX, f64::min)
}

#[test]
fn no_plant_stands_on_the_track_or_the_deck_of_a_rail_bridge() {
    let (_dir, env, proj, p) = setup_with(Opts {
        density: 2.0,
        extras: Extras::Rail,
        ..Opts::default()
    });
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert!(
        generated.rail.is_some(),
        "the fixture has a railway that the rail stage lays"
    );
    assert!(
        generated.vegetation.len() > 500,
        "{} plants",
        generated.vegetation.len()
    );
    // the map is a grid projection, so the line is not at the y of the latitude: the line is the one the pieces of track
    // stand on (their origins are at their middles), the deck is where the bridge pieces are
    let mut pieces: Vec<&PlacedObject> = generated
        .objects
        .iter()
        .filter(|o| o.model.contains("\\rail\\"))
        .collect();
    pieces.sort_by(|a, b| a.x.total_cmp(&b.x));
    let line: Vec<(f64, f64)> = pieces.iter().map(|o| (o.x, o.y)).collect();
    let bridge: Vec<f64> = pieces
        .iter()
        .filter(|o| o.model.contains("bridge"))
        .map(|o| o.x)
        .collect();
    assert!(bridge.len() >= 3, "the bridge is built: {bridge:?}");
    let (deck_from, deck_to) = (
        bridge.iter().copied().fold(f64::MAX, f64::min) + 8.0,
        bridge.iter().copied().fold(f64::MIN, f64::max) - 8.0,
    );
    // the bed is 5 m wide and a tree keeps 4 m from it; a deck keeps 2 m from its own width, as a road bridge does
    let (bed, deck) = (2.5 + 4.0, 2.5 + 2.0);
    let near = |from: f64, to: f64, within: f64| -> Vec<(f64, f64)> {
        generated
            .vegetation
            .iter()
            .filter(|o| o.x > from && o.x < to && from_line(&line, o) < within - 0.05)
            .map(|o| (o.x, o.y))
            .collect()
    };
    let (first, last) = (line[0].0 + 10.0, line[line.len() - 1].0 - 10.0);
    assert_eq!(
        near(first, deck_from - 20.0, bed),
        Vec::new(),
        "plants on the bed"
    );
    assert_eq!(
        near(deck_to + 20.0, last, bed),
        Vec::new(),
        "plants on the bed"
    );
    assert_eq!(
        near(deck_from, deck_to, deck),
        Vec::new(),
        "plants on the deck"
    );
    // the stage still plants beside the line: the test would pass on a map with no forest
    assert!(near(first, last, 30.0).len() > 20);
    assert!(
        generated
            .violations
            .iter()
            .all(|v| v.rule != Rule::TreeOnRail),
        "{:?}",
        generated.violations
    );
}

#[test]
fn no_plant_stands_on_the_bed_of_a_railway_that_got_no_track() {
    let (_dir, env, proj, p) = setup_with(Opts {
        density: 2.0,
        extras: Extras::RailAndUnlaid,
        ..Opts::default()
    });
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    // the stretch is a hairpin that no track set follows: left out, no piece of track stands on it
    assert!(
        generated
            .violations
            .iter()
            .any(|v| v.rule == Rule::RailGap && v.message.contains("is left out")),
        "{:?}",
        generated.violations
    );
    let frame = read_source(&proj, &p).unwrap().frame;
    let at = |dx: f64, dy: f64| {
        frame
            .to_map(lat_of(UNLAID_AT.1 + dy), lon_of(UNLAID_AT.0 + dx))
            .unwrap()
    };
    let line = [at(0.0, 0.0), at(UNLAID_LEN, 0.0), at(0.0, 3.0)];
    assert!(
        !generated
            .objects
            .iter()
            .any(|o| o.model.contains("\\rail\\") && from_line(&line, o) < 30.0),
        "a piece of track stands near the stretch"
    );
    // it is painted as a bed, so it is kept free like one: the bed's half width and the 4 m of a tree
    let near = |within: f64| {
        generated
            .vegetation
            .iter()
            .filter(|o| from_line(&line, o) < within)
            .count()
    };
    assert_eq!(near(2.5 + 4.0 - 0.05), 0, "plants on the bed");
    assert!(near(40.0) > 20, "the forest stands around the bed");
}

#[test]
fn a_row_of_trees_beside_a_railway_that_was_moved_follows_the_track() {
    let (_dir, env, proj, p) = setup_with(Opts {
        extras: Extras::RailCorner,
        ..Opts::default()
    });
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    // the rail stage widens the corner: the track leaves the line of OpenStreetMap by more than 10 m there
    let mut pieces: Vec<&PlacedObject> = generated
        .objects
        .iter()
        .filter(|o| o.model.contains("\\rail\\"))
        .collect();
    pieces.sort_by(|a, b| a.x.total_cmp(&b.x));
    let line: Vec<(f64, f64)> = pieces.iter().map(|o| (o.x, o.y)).collect();
    assert!(line.len() > 20, "the railway is laid");
    let oaks: Vec<&PlacedObject> = generated
        .vegetation
        .iter()
        .filter(|o| o.model.contains("quercus"))
        .collect();
    // the row lies 6 m beside the line of OpenStreetMap: where the track was moved it follows the track, a row that
    // did not would be left on the old line, 6 to 15 m from the track, and the part inside the bed dropped
    let beside = oaks
        .iter()
        .filter(|o| o.x > 160.0 && o.x < 460.0 && from_line(&line, o) < 8.0)
        .count();
    assert!(
        beside >= 35,
        "{beside} oaks of the row stand beside the track"
    );
}

#[test]
fn the_export_sinks_the_belt_pines_by_the_set_depth() {
    // the belt of the alpine tree line (see `the_stage_builds_the_alpine_tree_line_with_the_stand_ins`), built with and without a sink
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1400.0,
        nasdara: true,
        stand_ins: true,
        ..Opts::default()
    });
    let build = |sink: f64| {
        let mut p = p.clone();
        p.vegetation.belt_pine_sink_m = (sink, sink);
        generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap()
    };
    let plain = build(0.0);
    let sunk = build(1.5);
    assert_eq!(plain.vegetation, sunk.vegetation, "the sink moves no plant");
    let mut pines = 0;
    for ((o, h0), h1) in sunk
        .vegetation
        .iter()
        .zip(&plain.vegetation_heights)
        .zip(&sunk.vegetation_heights)
    {
        let is_pine = o.model.to_lowercase().contains("t_pinussylvestris_1")
            && o.id.as_ref().unwrap().feature.starts_with("dwarf_pine");
        let drop = f64::from(*h0) - f64::from(*h1);
        if is_pine {
            pines += 1;
            assert!((drop - 1.5).abs() < 1e-3, "{} sinks by {drop}", o.model);
        } else {
            assert!(drop.abs() < 1e-6, "{} sinks by {drop}", o.model);
        }
    }
    assert!(pines > 0, "no small pine in the belt");
}

#[test]
fn the_export_sinks_the_belt_pines_by_a_depth_in_the_range() {
    // the default range 2.5 to 2.9 m against no sink at all: every belt pine stands in the range below, and they differ
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1400.0,
        nasdara: true,
        stand_ins: true,
        ..Opts::default()
    });
    let build = |sink: Option<(f64, f64)>| {
        let mut p = p.clone();
        if let Some(sink) = sink {
            p.vegetation.belt_pine_sink_m = sink;
        }
        generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap()
    };
    let plain = build(Some((0.0, 0.0)));
    let sunk = build(None);
    assert_eq!(plain.vegetation, sunk.vegetation, "the sink moves no plant");
    let mut drops = Vec::new();
    for ((o, h0), h1) in sunk
        .vegetation
        .iter()
        .zip(&plain.vegetation_heights)
        .zip(&sunk.vegetation_heights)
    {
        let drop = f64::from(*h0) - f64::from(*h1);
        let is_pine = o.model.to_lowercase().contains("t_pinussylvestris_1")
            && o.id.as_ref().unwrap().feature.starts_with("dwarf_pine");
        if is_pine {
            assert!((2.5 - 1e-3..=2.9 + 1e-3).contains(&drop), "{drop}");
            drops.push(drop);
        } else {
            assert!(drop.abs() < 1e-6, "{} sinks by {drop}", o.model);
        }
    }
    assert!(drops.len() > 5, "{} belt pines", drops.len());
    let lo = drops.iter().copied().fold(f64::MAX, f64::min);
    let hi = drops.iter().copied().fold(f64::MIN, f64::max);
    assert!(hi - lo > 0.1, "the depths do not differ: {lo} to {hi}");
}

#[test]
fn a_moved_belt_pine_keeps_the_sink_through_the_export() {
    // the stage's own sink for an edited plant, end to end: one belt pine moved 3 m inside the belt stands
    // `sink` below where the same edit puts it without a sink
    let (_dir, env, proj, mut p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1400.0,
        nasdara: true,
        stand_ins: true,
        ..Opts::default()
    });
    p.vegetation.belt_pine_sink_m = (0.0, 0.0);
    let control = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let frame = read_source(&proj, &p).unwrap().frame;
    // the sink moves no plant (the two tests above), so one build finds the pine for both
    // the pine nearest the middle of the map, where the belt is
    let pine = control
        .vegetation
        .iter()
        .filter(|o| {
            o.model.to_lowercase().contains("t_pinussylvestris_1")
                && o.id.as_ref().unwrap().feature.starts_with("dwarf_pine")
        })
        .min_by(|a, b| {
            let d = |o: &&PlacedObject| (o.x - 500.0).hypot(o.y - 500.0);
            d(a).total_cmp(&d(b))
        })
        .expect("a small pine in the belt")
        .clone();
    let to_geo = |x: f64, y: f64| frame.to_geo(x, y).unwrap();
    let to = (pine.x + 3.0, pine.y);
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: pine.id.clone().unwrap(),
            generated_model: pine.model.clone(),
            generated_at: to_geo(pine.x, pine.y),
            generated_yaw_deg: pine.yaw.to_degrees(),
            edit: ObjectAction::Moved {
                at: to_geo(to.0, to.1),
                yaw_deg: 0.0,
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    let height_of_moved = |sink: f64| {
        let mut p = p.clone();
        p.vegetation.belt_pine_sink_m = (sink, sink);
        let edited = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
        let i = edited
            .vegetation
            .iter()
            .position(|o| o.id == pine.id && (o.x - to.0).abs() < 0.1)
            .expect("the moved pine");
        f64::from(edited.vegetation_heights[i])
    };
    let drop = height_of_moved(0.0) - height_of_moved(1.5);
    assert!((drop - 1.5).abs() < 1e-3, "the moved pine sinks by {drop}");
}

/// The trees of the forest fill of a build whose plant models are `half` m wide on either side, at `[vegetation]
/// density` 1.
fn forest_with_models_of(half: f32) -> Vec<PlacedObject> {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    write_archive_of(
        &env.server,
        "addons/plants.pbo",
        "DZ\\plants",
        "dz\\plants\\",
        &plant_model_of(half),
    );
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let opts = Opts {
        density: 1.0,
        ..Opts::default()
    };
    let p = project_with(&proj, opts);
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    generated
        .vegetation
        .into_iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature.starts_with("forest:"))
        })
        .collect()
}

#[test]
fn the_stage_hands_over_the_crowns() {
    // the radius of a crown is half the larger side of the model's box (design 9.9): trees of 2 m and of 8 m radius
    // stand a crown apart, so the wide ones stand much further apart
    let narrow = forest_with_models_of(2.0);
    let wide = forest_with_models_of(8.0);
    assert!(narrow.len() > 300, "{} narrow trees", narrow.len());
    assert!(
        narrow.len() > 3 * wide.len(),
        "{} narrow and {} wide trees",
        narrow.len(),
        wide.len()
    );
    assert!(wide.len() > 20, "{} wide trees", wide.len());
    for (trees, radius) in [(&narrow, 2.0), (&wide, 8.0)] {
        let mut nearest = f64::INFINITY;
        for (i, a) in trees.iter().enumerate() {
            for b in trees.iter().skip(i + 1) {
                let d = (a.x - b.x).hypot(a.y - b.y) / (radius * (a.scale + b.scale));
                nearest = nearest.min(d);
            }
        }
        // the closest stands keep 0.65 of the crowns (and 3 m: more than that for the narrow trees)
        assert!(nearest >= 0.65 - 1.0e-9, "{nearest} crowns apart");
    }
}

// --- measured tree cover ----------------------------------------------------------------------------------------------

fn report_of(proj: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_build_without_tree_cover_is_unchanged() {
    let (_dir, env, proj, p) = setup();
    assert_eq!(p.sources.tree_cover, []);
    // with the stage: the plants as before there was tree cover, and nothing measured
    let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(plants_digest(&with), PLANTS_DIGEST);
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let report = report_of(&proj);
    let v = &report["vegetation"];
    assert_eq!(v["density_measured_share"].as_f64(), Some(0.0), "{v}");
    assert_eq!(v["density_by_source"], serde_json::json!({}));
    assert_eq!(v.get("tree_limit_m"), Some(&serde_json::Value::Null));
    // without it: the build as it was before the stage
    let without = generate_with(&proj, &p, &env.tools(), digest_stages(), &quiet).unwrap();
    build_with(&proj, &env.tools(), digest_stages(), &quiet).unwrap();
    assert_eq!(off_digest(&without, &report_of(&proj)), OFF_DIGEST);
}

#[test]
fn the_report_says_what_was_measured() {
    let (_dir, env, proj, mut p) = setup();
    // the west half from the first file, the rest from the second; the third lies far away
    let centre = 300;
    list_cover(
        &proj,
        &mut p,
        listed("west.tif", "CC BY 4.0", false),
        &cover_tiff(WEST, |c| if c < centre { 5 } else { 255 }),
    );
    list_cover(
        &proj,
        &mut p,
        listed("all.tif", "CC BY 4.0", false),
        &cover_tiff(WEST, |_| 5),
    );
    list_cover(
        &proj,
        &mut p,
        listed("far.tif", "CC BY 4.0", false),
        &cover_tiff(20.0, |_| 5),
    );
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let report = report_of(&proj);
    let v = &report["vegetation"];
    let measured = v["density_measured_share"].as_f64().unwrap();
    assert!(measured > 0.99, "{v}");
    let by = &v["density_by_source"];
    assert_eq!(by.as_object().unwrap().len(), 3, "{v}");
    let west = by["treecover/west.tif"].as_f64().unwrap();
    let all = by["treecover/all.tif"].as_f64().unwrap();
    assert!((0.4..0.6).contains(&west), "{v}");
    assert!((west + all - 1.0).abs() < 0.01, "{v}");
    assert_eq!(v.get("size_line_m"), Some(&serde_json::Value::Null));
    assert_eq!(by["treecover/far.tif"].as_f64(), Some(0.0), "{v}");
    assert_eq!(v.get("tree_limit_m"), Some(&serde_json::Value::Null));
    // and the trees follow it: 5 % (floored to 10 %) is far thinner than the random forest
    let thin = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let trees = thin.vegetation_report.unwrap().by_fill["forest"];
    p.sources.tree_cover.clear();
    let random = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let before = random.vegetation_report.unwrap().by_fill["forest"];
    assert!(trees * 2 < before, "{trees} of {before}");
}

#[test]
fn the_report_says_where_the_trees_get_small() {
    // about 1770 m at the west edge to 2370 m at the east
    let (_dir, env, proj, mut p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1400.0,
        ..Opts::default()
    });
    // trees up to about 1870 m, by a file that also counts low growth: the bands stay
    let tree_top = (lon_of(150.0) - WEST) / 0.00005;
    let mut entry = listed("eu.tif", "Free and open", false);
    entry.low_growth = true;
    let cover = cover_tiff(WEST, |c| if f64::from(c) < tree_top { 80 } else { 0 });
    list_cover(&proj, &mut p, entry, &cover);
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let v = &report_of(&proj)["vegetation"];
    assert_eq!(v.get("tree_limit_m"), Some(&serde_json::Value::Null));
    let size_line = v["size_line_m"].as_f64().unwrap();
    assert!((1850.0..2000.0).contains(&size_line), "{v}");
}

#[test]
fn the_report_says_where_the_tree_line_comes_from() {
    // about 1680 m at the west edge to 2280 m at the east, and forest in the west up to about 1860 m
    let (_dir, env, proj, mut p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1300.0,
        ..Opts::default()
    });
    let line = |p: &Project| {
        let report = generate_with(&proj, p, &env.tools(), on(), &quiet)
            .unwrap()
            .vegetation_report
            .unwrap();
        let v = serde_json::to_value(report).unwrap();
        (
            v["tree_line_m"].as_f64(),
            v["tree_line_from"].as_str().map(str::to_owned),
        )
    };
    let from = |line: f64, source: &str| (Some(line), Some(source.to_owned()));
    // forest to the top of the map: the height of the profile
    assert_eq!(line(&p), from(2000.0, "profile"));
    let mut ground = GroundEdits::default();
    ground
        .add_area(ground_square(
            &p,
            (800.0, 500.0),
            500.0,
            SurfaceClass::Grass,
        ))
        .unwrap();
    ground.save(&proj).unwrap();
    let (drawn, source) = line(&p);
    assert_eq!(source.as_deref(), Some("drawn_wood"));
    let drawn = drawn.unwrap();
    assert!((1850.0..=1900.0).contains(&drawn), "{drawn}");
    // measured trees win over it
    list_cover(
        &proj,
        &mut p,
        listed("hansen.tif", "CC BY 4.0", false),
        &cover_below(0.6, 1300.0, 1740.0),
    );
    let (measured, source) = line(&p);
    assert_eq!(source.as_deref(), Some("tree_cover"));
    assert!(measured.unwrap() < drawn, "{measured:?}");
    // and the project's own bands over everything
    p.vegetation.bands = vec![BandSetting {
        below_m: 1750.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: std::collections::BTreeMap::new(),
    }];
    assert_eq!(line(&p), from(1750.0, "bands"));
}

#[test]
fn painted_scrub_near_the_tree_line_is_mountain_pine() {
    // forest in the west up to about 1860 m, grass above it and a square of painted scrub on that
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.6,
        base_m: 1300.0,
        ..Opts::default()
    });
    let mut ground = GroundEdits::default();
    for (at, half, class) in [
        ((800.0, 500.0), 500.0, SurfaceClass::Grass),
        ((650.0, 500.0), 130.0, SurfaceClass::Scrub),
    ] {
        ground.add_area(ground_square(&p, at, half, class)).unwrap();
    }
    ground.save(&proj).unwrap();
    let built = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = built.vegetation_report.as_ref().unwrap();
    let report = serde_json::to_value(report).unwrap();
    assert_eq!(report["tree_line_from"], "drawn_wood");
    let (mut pines, mut scrub) = (0, 0);
    for o in &built.vegetation {
        let feature = o.id.as_ref().map_or("", |id| id.feature.as_str());
        let inside = (o.x - 650.0).abs() <= 131.0 && (o.y - 500.0).abs() <= 131.0;
        if feature.starts_with("dwarf_pine/thicket") && o.x > 500.0 {
            assert!(inside, "{feature} at {} {}", o.x, o.y);
            pines += 1;
        }
        scrub += usize::from(inside && feature.starts_with("scrub"));
    }
    assert!(pines > 500, "{pines}");
    assert_eq!(scrub, 0);
}

#[test]
fn a_mountain_map_without_tree_cover_is_warned() {
    let said = |base_m: f32, slope: f64, climate: Climate| {
        let (_dir, env, proj, mut p) = setup_with(Opts {
            slope,
            base_m,
            climate,
            ..Opts::default()
        });
        let count = |p: &Project| {
            generate_with(&proj, p, &env.tools(), on(), &quiet)
                .unwrap()
                .warnings
                .iter()
                .filter(|w| w.contains("naves treecover fetch"))
                .count()
        };
        let without = count(&p);
        list_cover(
            &proj,
            &mut p,
            listed("all.tif", "CC BY 4.0", false),
            &cover_tiff(WEST, |_| 60),
        );
        (without, count(&p))
    };
    assert_eq!(said(1400.0, 0.6, Climate::Temperate), (1, 0));
    // no ground above the line, and a profile without a belt
    assert_eq!(said(500.0, 0.6, Climate::Temperate), (0, 0));
    assert_eq!(said(700.0, 0.5, Climate::Cold), (0, 0));
}

#[test]
fn a_map_above_the_tree_line_is_warned_only_when_the_stage_runs() {
    let (_dir, env, proj, p) = setup_with(Opts {
        base_m: 2500.0,
        ..Opts::default()
    });
    let said = |g: &Generated| g.warnings.iter().any(|w| w.contains("no forest"));
    let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert!(said(&with), "{:?}", with.warnings);
    let without = generate_with(&proj, &p, &env.tools(), off(), &quiet).unwrap();
    assert!(!said(&without), "{:?}", without.warnings);
}

/// Lists a non-commercial file, a CC BY 4.0 one and one that no place uses.
fn list_three(proj: &Path, p: &mut Project) {
    let cover = cover_tiff(WEST, |c| if c < 300 { 60 } else { 255 });
    list_cover(proj, p, listed("own.tif", "Survey terms, NC", true), &cover);
    let cover = cover_tiff(WEST, |_| 60);
    list_cover(proj, p, listed("hansen.tif", "CC BY 4.0", false), &cover);
    let cover = cover_tiff(20.0, |_| 60);
    list_cover(
        proj,
        p,
        listed("unused.tif", "Free and open", false),
        &cover,
    );
}

#[test]
fn the_credits_name_the_tree_cover() {
    let (_dir, env, proj, mut p) = setup();
    list_three(&proj, &mut p);
    // the licence is linked however it is spelled
    let cover = cover_tiff(20.0, |_| 60);
    list_cover(
        &proj,
        &mut p,
        listed("dashes.tif", "cc-by-4.0", false),
        &cover,
    );
    let out = build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let text = std::fs::read_to_string(out.mod_dir.join("ATTRIBUTION.txt")).unwrap();
    for block in [
        "\nTree cover: Credit own.tif\nLicence: Survey terms, NC (non-commercial)\n",
        "\nTree cover: Credit hansen.tif\nLicence: CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/)\n",
        "\nTree cover: Credit unused.tif\nLicence: Free and open\n",
        "\nTree cover: Credit dashes.tif\nLicence: cc-by-4.0 (https://creativecommons.org/licenses/by/4.0/)\n",
    ] {
        assert!(text.contains(block), "{block}: {text}");
    }
    assert!(
        text.starts_with("NON-COMMERCIAL USE ONLY\nThe tree cover data"),
        "{text}"
    );
    assert!(!text.contains("satellite images"), "{text}");
    let mission = std::fs::read_to_string(out.mission_dir.join("ATTRIBUTION.txt")).unwrap();
    assert_eq!(mission, text);
    let mod_cpp = std::fs::read_to_string(out.mod_dir.join("mod.cpp")).unwrap();
    assert!(mod_cpp.contains("Non-commercial use only"), "{mod_cpp}");
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("tree cover") && w.contains("Credit own.tif")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn with_the_stage_off_the_credits_do_not() {
    let (_dir, env, proj, mut p) = setup();
    list_three(&proj, &mut p);
    // a file that is gone does not stop a build that does not read it
    p.sources.tree_cover.push(listed("gone.tif", "NC", true));
    p.save(&proj).unwrap();
    let out = build_with(&proj, &env.tools(), digest_stages(), &quiet).unwrap();
    let text = std::fs::read_to_string(out.mod_dir.join("ATTRIBUTION.txt")).unwrap();
    assert!(!text.contains("Tree cover"), "{text}");
    assert!(!text.contains("NON-COMMERCIAL"), "{text}");
    let mod_cpp = std::fs::read_to_string(out.mod_dir.join("mod.cpp")).unwrap();
    assert!(!mod_cpp.contains("Non-commercial"), "{mod_cpp}");
    assert!(
        !out.warnings.iter().any(|w| w.contains("non-commercial")),
        "{:?}",
        out.warnings
    );
    let generated = generate_with(&proj, &p, &env.tools(), digest_stages(), &quiet).unwrap();
    assert_eq!(off_digest(&generated, &report_of(&proj)), OFF_DIGEST);
}

#[test]
fn a_missing_tree_cover_file_stops_the_build() {
    let (_dir, env, proj, mut p) = setup();
    p.sources
        .tree_cover
        .push(listed("gone.tif", "CC BY 4.0", false));
    p.save(&proj).unwrap();
    let steps = std::sync::Mutex::new(Vec::new());
    let progress = |line: &str| steps.lock().unwrap().push(line.to_owned());
    let error = build_with(&proj, &env.tools(), on(), &progress).unwrap_err();
    assert!(error.to_string().contains("treecover/gone.tif"), "{error}");
    assert!(
        error.to_string().contains("cannot read the file"),
        "{error}"
    );
    assert_eq!(
        *steps.lock().unwrap(),
        ["Loading the project"],
        "found before any work"
    );
    // one that is no GeoTIFF
    p.sources.tree_cover.clear();
    list_cover(
        &proj,
        &mut p,
        listed("broken.tif", "CC BY 4.0", false),
        b"not a tiff",
    );
    let error = build_with(&proj, &env.tools(), on(), &quiet).unwrap_err();
    assert!(
        error.to_string().contains("treecover/broken.tif"),
        "{error}"
    );
}

/// A file that goes after the build has looked for it stops the build too: no map without the plants is installed.
#[test]
fn a_build_stops_when_the_plants_go_while_it_runs() {
    let (_dir, env, proj, mut p) = setup();
    let entry = listed("goes.tif", "CC BY 4.0", false);
    let cover = proj.join(&entry.path);
    list_cover(&proj, &mut p, entry, &cover_tiff(WEST, |_| 60));
    let plants = env.server.join("addons/plants.pbo");
    for path in [cover, plants] {
        let bytes = std::fs::read(&path).unwrap();
        let progress = |line: &str| {
            if line == "Reading the elevation data" {
                std::fs::remove_file(&path).unwrap();
            }
        };
        let built = build_with(&proj, &env.tools(), on(), &progress);
        assert!(!path.exists(), "the build came to the elevation data");
        let error = built.unwrap_err().to_string();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(error.contains(name), "{error}");
        assert!(!proj.join("build").exists());
        std::fs::write(&path, bytes).unwrap();
    }
}

/// The cells of the forest between `from` and `to` (map metres, west to east) with a deciduous floor.
fn deciduous_between(g: &Generated, from: f64, to: f64) -> usize {
    let cell = g.surfaces.cell_m;
    let centres = |n: u32| (f64::from(n) + 0.5) * cell;
    (0..g.surfaces.size)
        .flat_map(|col| (0..g.surfaces.size).map(move |row| (centres(col), centres(row))))
        .filter(|&(x, y)| {
            (from..to).contains(&x)
                && (FOREST.0..FOREST.1).contains(&y)
                && g.surfaces.at(x, y) == SurfaceClass::ForestDeciduous
        })
        .count()
}

/// The tree cover of a map of [`dem`] with `slope` and `base_m`: 80 % below `trees_below_m` of height, 0 above.
fn cover_below(slope: f64, base_m: f32, trees_below_m: f64) -> Vec<u8> {
    cover_tiff(WEST, |c| {
        let height = f64::from(base_m) + slope * f64::from(c) * 3.755;
        if height < trees_below_m { 80 } else { 0 }
    })
}

#[test]
fn the_floor_uses_the_moved_tree_line() {
    // a cold map: about 1010 m at x = 0 to 1510 m at x = 1000; the profile's line is at 1200 m, birch and spruce
    // below it. The measured trees reach 1390 m, so the line moves to 1400 m.
    let (slope, base_m) = (0.5, 700.0);
    let (_dir, env, proj, mut p) = setup_with(Opts {
        slope,
        base_m,
        climate: Climate::Cold,
        ..Opts::default()
    });
    // 1320 m and more: above the old line whatever its wander and transition do
    let (from, to) = (630.0, 750.0);
    let unmoved = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(deciduous_between(&unmoved, from, to), 0);
    list_cover(
        &proj,
        &mut p,
        listed("hansen.tif", "CC BY 4.0", false),
        &cover_below(slope, base_m, 1390.0),
    );
    let moved = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert!(
        deciduous_between(&moved, from, to) > 100,
        "{}",
        deciduous_between(&moved, from, to)
    );
    assert!(
        !moved
            .violations
            .iter()
            .any(|v| v.rule == Rule::TreeAboveTreeLine),
        "{:?}",
        moved.violations
    );
    // the planting follows: trees of the forest above the old line, counted in the moved band
    let trees = |g: &Generated| {
        g.vegetation
            .iter()
            .filter(|o| {
                o.id.as_ref().unwrap().feature.starts_with("forest:")
                    && o.model.contains("\\t_")
                    && (from..to).contains(&o.x)
            })
            .count()
    };
    assert_eq!(trees(&unmoved), 0);
    assert!(trees(&moved) > 20, "{}", trees(&moved));
    let bands = |g: &Generated| g.vegetation_report.clone().unwrap().by_band;
    assert!(bands(&unmoved).contains_key("below_1200m"));
    let by_band = bands(&moved);
    assert!(by_band.contains_key("below_1400m"), "{by_band:?}");
    assert!(!by_band.contains_key("below_1200m"), "{by_band:?}");
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    assert_eq!(
        report_of(&proj)["vegetation"]["tree_limit_m"].as_f64(),
        Some(1400.0)
    );
}

/// The progress lines of a build of `p` that name the tree cover fetch.
fn fetch_hints(proj: &Path, p: &Project, env: &FakeEnv, stages: Stages) -> usize {
    let lines = std::cell::RefCell::new(Vec::new());
    let progress = |line: &str| lines.borrow_mut().push(line.to_string());
    generate_with(proj, p, &env.tools(), stages, &progress).unwrap();
    lines
        .into_inner()
        .iter()
        .filter(|l| l.contains("naves treecover fetch"))
        .count()
}

#[test]
fn the_build_says_once_that_the_density_is_random() {
    let (_dir, env, proj, mut p) = setup();
    assert_eq!(fetch_hints(&proj, &p, &env, on()), 1);
    assert_eq!(fetch_hints(&proj, &p, &env, off()), 0);
    // a map without forest has nothing to say
    let mut ground = GroundEdits::default();
    ground
        .add_area(ground_square(
            &p,
            (500.0, 500.0),
            500.0,
            SurfaceClass::Grass,
        ))
        .unwrap();
    ground.save(&proj).unwrap();
    assert_eq!(fetch_hints(&proj, &p, &env, on()), 0);
    std::fs::remove_file(proj.join("edits/ground.toml")).unwrap();
    // nor does a project that lists a file
    list_cover(
        &proj,
        &mut p,
        listed("all.tif", "CC BY 4.0", false),
        &cover_tiff(WEST, |_| 60),
    );
    assert_eq!(fetch_hints(&proj, &p, &env, on()), 0);
}

#[test]
fn the_belt_is_assumed_above_the_highest_trees() {
    // about 1780 m at x = 0 to 2380 m at x = 1000: the profile's belt covers 70 % of its ground, the assumed one
    // above trees up to 2150 m at most 45 %
    let (slope, base_m) = (0.6, 1400.0);
    let (_dir, env, proj, mut p) = setup_with(Opts {
        slope,
        base_m,
        ..Opts::default()
    });
    let high = |g: &Generated| belt_of(g).iter().filter(|o| o.x > 750.0).count();
    let without = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    list_cover(
        &proj,
        &mut p,
        listed("hansen.tif", "CC BY 4.0", false),
        &cover_below(slope, base_m, 2140.0),
    );
    let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let (without, with) = (high(&without), high(&with));
    assert!(with * 2 < without, "{with} of {without}");
}

// --- following the slope (plant models design 5.6) -------------------------------------------------------------------

/// The size of the test grounds: cells of 1 m.
const GROUND_SIZE: u16 = 65;

fn ground(height: impl Fn(f64, f64) -> f64) -> Heightmap {
    let h = (0..GROUND_SIZE)
        .flat_map(|row| (0..GROUND_SIZE).map(move |col| (col, row)))
        .map(|(col, row)| {
            #[expect(clippy::cast_possible_truncation, reason = "a height")]
            let h = height(f64::from(col), f64::from(row)) as f32;
            h
        })
        .collect();
    Heightmap {
        size: u32::from(GROUND_SIZE),
        cell_m: 1.0,
        h,
    }
}

/// A plane that rises by `deg` degrees towards the compass direction `uphill_deg`.
fn plane(deg: f64, uphill_deg: f64) -> Heightmap {
    let rise = deg.to_radians().tan();
    let (east, north) = uphill_deg.to_radians().sin_cos();
    ground(|x, y| rise * (x * east + y * north))
}

/// One plant as the stage stands it, before it follows the slope.
fn standing(hm: &Heightmap, model: &str, at: (f64, f64), tilt: Tilt) -> VegetationBuilt {
    let sample = hm.sample(at.0, at.1);
    let slope = f64::from(sample.dz_dx.hypot(sample.dz_dy));
    #[expect(clippy::cast_possible_truncation, reason = "a height")]
    let height = (hm.sample_game(at.0, at.1) - slope * SINK_PER_SLOPE_M) as f32;
    VegetationBuilt {
        objects: vec![PlacedObject {
            id: None,
            model: model.to_owned(),
            x: at.0,
            y: at.1,
            yaw: 1.0,
            scale: 1.0,
        }],
        heights: vec![height],
        tilts: vec![tilt],
        feet: Feet::default(),
        orphans: Vec::new(),
        applied: Vec::new(),
        report: VegetationReport::default(),
        violations: Vec::new(),
        warnings: Vec::new(),
    }
}

const MIDDLE: (f64, f64) = (32.0, 32.0);

/// The plant of [`standing`] as it is now: the object, its height and its lean.
fn only(built: &VegetationBuilt) -> (&PlacedObject, f32, Tilt) {
    (
        built.objects.first().unwrap(),
        *built.heights.first().unwrap(),
        *built.tilts.first().unwrap(),
    )
}

fn flat_mugo() -> &'static str {
    LIBRARY.first().unwrap().path
}

fn full_mugo() -> &'static str {
    LIBRARY.last().unwrap().path
}

/// The lean in degrees of `model` in the middle of a plane of `slope` degrees, without random lean.
fn lean_on(model: &str, slope: f64) -> f64 {
    let hm = plane(slope, 90.0);
    let mut built = standing(&hm, model, MIDDLE, Tilt::default());
    follow_slope(&mut built, &hm);
    only(&built).2.angle.to_degrees()
}

/// The sink of the only plant of `built` below the ground.
fn sink(built: &VegetationBuilt, hm: &Heightmap) -> f64 {
    let (o, height, _) = only(built);
    hm.sample_game(o.x, o.y) - f64::from(height)
}

/// The up axis of the only plant of `built` is the normal of a plane of `slope` degrees rising towards `uphill_deg`.
fn assert_up_is_the_normal(built: &VegetationBuilt, slope: f64, uphill_deg: f64) {
    let (object, height, tilt) = only(built);
    let t = plant_transform(object, height, tilt);
    // the normal of the plane in the world's axes east, up, north: it leans away from uphill
    let (east, north) = uphill_deg.to_radians().sin_cos();
    let (s, c) = slope.to_radians().sin_cos();
    let normal = [-s * east, c, -s * north];
    let up = t.get(3..6).unwrap();
    for (got, want) in up.iter().zip(normal) {
        assert!(
            (f64::from(*got) - want).abs() < 2e-3,
            "uphill {uphill_deg}: up {up:?}, normal {normal:?}"
        );
    }
}

#[test]
fn a_flat_plant_lies_on_the_slope() {
    let hm = plane(20.0, 90.0);
    let mut built = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
    follow_slope(&mut built, &hm);
    assert!((only(&built).2.angle.to_degrees() - 20.0).abs() < 0.1);
    assert_up_is_the_normal(&built, 20.0, 90.0);
    assert!(sink(&built, &hm).abs() < 1e-3, "{}", sink(&built, &hm));
}

#[test]
fn a_flat_plant_stops_at_35_degrees() {
    let hm = plane(45.0, 90.0);
    let mut built = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
    follow_slope(&mut built, &hm);
    assert!((only(&built).2.angle.to_degrees() - 35.0).abs() < 1e-6);
    // only the part of the slope that it does not follow still sinks it
    let rest = SINK_PER_SLOPE_M * (1.0 - 35.0_f64.to_radians().tan());
    assert!((sink(&built, &hm) - rest).abs() < 1e-3);
}

#[test]
fn a_full_grown_one_takes_half() {
    assert!((lean_on(full_mugo(), 20.0) - 10.0).abs() < 0.1);
    assert!((lean_on(full_mugo(), 40.0) - 15.0).abs() < 0.1);
}

#[test]
fn a_full_grown_one_is_sunk_for_the_half_it_does_not_follow() {
    let hm = plane(20.0, 90.0);
    let mut built = standing(&hm, full_mugo(), MIDDLE, Tilt::default());
    follow_slope(&mut built, &hm);
    let tan = |deg: f64| deg.to_radians().tan();
    let rest = SINK_PER_SLOPE_M * (tan(20.0) - tan(10.0));
    assert!((sink(&built, &hm) - rest).abs() < 1e-3);
}

#[test]
fn it_leans_downhill_in_every_direction() {
    for step in 0..8 {
        let uphill = f64::from(step) * 45.0;
        let hm = plane(20.0, uphill);
        let mut built = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
        follow_slope(&mut built, &hm);
        assert_up_is_the_normal(&built, 20.0, uphill);
    }
}

#[test]
fn the_slope_is_the_one_over_the_width_of_the_plant() {
    // level at the plant and up to 1 m east of it, then rising by 1 m per metre
    let hm = ground(|x, _| (x - 33.0).max(0.0));
    let mut built = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
    follow_slope(&mut built, &hm);
    // 0.5 m over the 3 m width
    assert!((only(&built).2.angle - (0.5_f64 / 3.0).atan()).abs() < 1e-6);
    assert!(
        sink(&built, &hm).abs() < 1e-6,
        "level at its foot, not sunk"
    );
    // a plant of half the size does not reach the rise
    let mut small = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
    small.objects.first_mut().unwrap().scale = 0.5;
    follow_slope(&mut small, &hm);
    assert_eq!(only(&small).2, Tilt::default());
}

#[test]
fn the_random_lean_and_the_slope_add_as_vectors() {
    // ground that falls towards the north by 20 degrees, a plant that already leans 5 degrees east
    let hm = plane(20.0, 180.0);
    let random = Tilt {
        angle: 5.0_f64.to_radians(),
        azimuth: std::f64::consts::FRAC_PI_2,
    };
    let mut built = standing(&hm, flat_mugo(), MIDDLE, random);
    follow_slope(&mut built, &hm);
    let got = only(&built).2;
    assert!((got.angle.to_degrees() - 5.0_f64.hypot(20.0)).abs() < 0.1);
    assert!((got.azimuth - (5.0_f64 / 20.0).atan()).abs() < 1e-3);
}

#[test]
fn a_game_bush_is_not_changed() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let bush = tags
        .iter()
        .find(|(_, t)| t.kind == Kind::Bush)
        .map(|(m, _)| m.clone())
        .unwrap();
    let hm = plane(20.0, 90.0);
    let random = Tilt {
        angle: 0.1,
        azimuth: 2.0,
    };
    let mut built = standing(&hm, &bush, MIDDLE, random);
    let before = built.clone();
    follow_slope(&mut built, &hm);
    assert_eq!(built, before);
}

#[test]
fn the_random_lean_stays_on_flat_ground() {
    let hm = ground(|_, _| 100.0);
    let random = Tilt {
        angle: 0.1,
        azimuth: 2.0,
    };
    let mut built = standing(&hm, flat_mugo(), MIDDLE, random);
    let before = built.clone();
    follow_slope(&mut built, &hm);
    assert_eq!(built, before);
}

#[test]
fn a_plant_at_the_edge_of_the_map_has_a_finite_lean() {
    let hm = plane(20.0, 45.0);
    for at in [(0.0, 0.0), (64.0, 64.0), (0.0, 32.0), (-10.0, 80.0)] {
        let mut built = standing(&hm, flat_mugo(), at, Tilt::default());
        follow_slope(&mut built, &hm);
        let tilt = only(&built).2;
        assert!(tilt.angle.is_finite() && tilt.azimuth.is_finite(), "{at:?}");
        assert!(tilt.angle <= 35.0_f64.to_radians(), "{at:?}");
        assert!(only(&built).1.is_finite(), "{at:?}");
    }
    // on the edge the slope is that of the ground that is there, not half of it
    let mut built = standing(&hm, flat_mugo(), (0.0, 32.0), Tilt::default());
    follow_slope(&mut built, &hm);
    assert!((only(&built).2.angle.to_degrees() - 20.0).abs() < 0.1);
}

#[test]
fn a_heightmap_without_a_cell_size_does_not_panic() {
    for cell_m in [f32::NAN, -1.0, 0.0] {
        let hm = Heightmap {
            cell_m,
            ..plane(20.0, 90.0)
        };
        let mut built = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
        follow_slope(&mut built, &hm);
        let tilt = only(&built).2;
        assert!(tilt.angle.is_finite() && tilt.azimuth.is_finite());
    }
}

#[test]
fn a_height_that_is_not_finite_changes_nothing() {
    let hm = ground(|x, _| if x > 33.0 { f64::NAN } else { x });
    let mut built = standing(&hm, flat_mugo(), MIDDLE, Tilt::default());
    let before = built.clone();
    follow_slope(&mut built, &hm);
    assert_eq!(built, before);
}

#[test]
fn the_stage_leans_a_library_plant_with_the_ground() {
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.2,
        ..Opts::default()
    });
    let build = || generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let control = build();
    let tree = control.vegetation.get(3).unwrap().clone();
    let frame = read_source(&proj, &p).unwrap().frame;
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: tree.id.clone().unwrap(),
            generated_model: tree.model.clone(),
            generated_at: frame.to_geo(tree.x, tree.y).unwrap(),
            generated_yaw_deg: tree.yaw.to_degrees(),
            edit: ObjectAction::Replaced {
                model: flat_mugo().to_owned(),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    let edited = build();
    let i = edited
        .vegetation
        .iter()
        .position(|o| o.id == tree.id)
        .unwrap();
    let o = edited.vegetation.get(i).unwrap();
    // the ground rises to about the east: the plant leans down the hill, to about the west
    let tilt = *edited.vegetation_tilts.get(i).unwrap();
    assert!((tilt.angle - 0.2_f64.atan()).abs() < 1e-3, "{tilt:?}");
    let sample = edited.heightmap.sample(o.x, o.y);
    let downhill = f64::from(-sample.dz_dx)
        .atan2(f64::from(-sample.dz_dy))
        .rem_euclid(std::f64::consts::TAU);
    assert!((downhill - 1.5 * std::f64::consts::PI).abs() < 0.1);
    assert!(
        (tilt.azimuth - downhill).abs() < 1e-2,
        "{tilt:?} {downhill}"
    );
    let ground = edited.heightmap.sample_game(o.x, o.y);
    assert!((ground - f64::from(*edited.vegetation_heights.get(i).unwrap())).abs() < 1e-3);
}

/// The bounding centre of the plant models of [`sunk_plants`]: above the author's zero, and beside it.
const PLANT_CENTRE: [f32; 3] = [0.5, 5.0, 0.0];

/// A built map on a slope whose plant models have their bounding centre at [`PLANT_CENTRE`], with what was generated
/// and every plant's transform in the staged world.
fn sunk_plants() -> (Generated, Vec<[f32; 12]>) {
    let (_dir, env, proj, p) = setup_with(Opts {
        slope: 0.2,
        ..Opts::default()
    });
    let model = with_box(
        boxed_model_bytes([-1.0, -6.0, -1.0], [1.0, 6.0, 1.0], PLANT_CENTRE),
        [-1.0, -6.0, -1.0, 1.0, 6.0, 1.0],
    );
    write_archive_of(
        &env.server,
        "addons/plants.pbo",
        "DZ\\plants",
        "dz\\plants\\",
        &model,
    );
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let written = staged_world(&proj)
        .objects
        .split_off(generated.objects.len())
        .into_iter()
        .map(|o| o.transform)
        .collect();
    (generated, written)
}

/// Fails unless each plant that `wanted` picks has its author's zero, `position - M * centre`, at the place the
/// stage gave it, on the ground less the sink by the slope.
fn assert_zero_on_the_ground(
    generated: &Generated,
    written: &[[f32; 12]],
    wanted: impl Fn(&PlacedObject, Tilt) -> bool,
) {
    assert_eq!(written.len(), generated.vegetation.len());
    let mut checked = 0;
    let mut scaled = 0;
    for ((object, tilt), transform) in generated
        .vegetation
        .iter()
        .zip(&generated.vegetation_tilts)
        .zip(written)
    {
        if !wanted(object, *tilt) {
            continue;
        }
        let zero: [f64; 3] = std::array::from_fn(|row| {
            let turned: f32 = (0..3)
                .map(|axis| transform[3 * axis + row] * PLANT_CENTRE[axis])
                .sum();
            f64::from(transform[9 + row] - turned)
        });
        assert!((zero[0] - object.x).abs() < 0.01, "{object:?}: {zero:?}");
        assert!((zero[2] - object.y).abs() < 0.01, "{object:?}: {zero:?}");
        let ground = generated.heightmap.sample(zero[0], zero[2]);
        let slope = f64::from(ground.dz_dx.hypot(ground.dz_dy));
        let height = generated.heightmap.sample_game(zero[0], zero[2]) - slope * SINK_PER_SLOPE_M;
        assert!(
            (zero[1] - height).abs() < 0.01,
            "{object:?}: zero at {} instead of {height}",
            zero[1]
        );
        checked += 1;
        scaled += usize::from((object.scale - 1.0).abs() > 0.05);
    }
    assert!(
        checked > 0 && scaled > 0,
        "{checked} checked, {scaled} scaled"
    );
}

#[test]
fn a_tree_stands_with_its_zero_on_the_ground() {
    let (generated, written) = sunk_plants();
    assert_zero_on_the_ground(&generated, &written, |o, _| o.model.contains("\\t_"));
}

#[test]
fn a_leaning_bush_stands_with_its_zero_on_the_ground() {
    let (generated, written) = sunk_plants();
    assert_zero_on_the_ground(&generated, &written, |_, tilt| tilt.angle > 0.0);
}

#[test]
fn no_plant_stands_in_the_water_or_in_a_dry_bed_and_the_banks_have_trees() {
    let opts = Opts {
        density: 1.0,
        slope: 0.01,
        extras: Extras::Water,
        ..Opts::default()
    };
    let (_dir, env, proj, p) = setup_with(opts);
    let stages = Stages {
        water: true,
        ..on()
    };
    let generated = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
    assert!(generated.water_report.is_some());
    let frame = naves_core::heightmap::MapGeo::new(&p).unwrap();
    // how many plants stand between `from` and `to` metres from the waterway drawn at `y`, away from its ends
    let beside = |y: f64, from: f64, to: f64| {
        let [a, b] = [110.0, 890.0].map(|x| frame.to_map(lat_of(y), lon_of(x)).unwrap());
        generated
            .vegetation
            .iter()
            .filter(|o| (200.0..800.0).contains(&o.x))
            .filter(|o| (from..to).contains(&segment_distance((o.x, o.y), a, b)))
            .count()
    };
    // the bed of a river is 15 m wide, that of a ditch 1.5 m
    assert_eq!(beside(RIVER_Y, 0.0, 7.5), 0);
    assert_eq!(beside(DITCH_Y, 0.0, 0.75), 0);
    assert!(beside(RIVER_Y, 7.5, 14.0) > 0, "no tree on the bank");
    assert!(beside(DITCH_Y, 0.75, 5.0) > 0, "no tree beside the ditch");
    // and the pieces of water keep nothing free where they lie in the bank: the stage's own check finds nothing
    assert!(
        generated
            .violations
            .iter()
            .all(|v| v.rule.id() != "tree_in_water"),
        "{:?}",
        generated.violations
    );
}
