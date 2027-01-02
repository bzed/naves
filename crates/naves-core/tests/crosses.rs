// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Summit crosses, wayside crosses and shrines (#140) on synthetic maps.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::crosses::{
    CROSS_PRESET, CrossBuilt, CrossInput, SUMMIT_CROSS, build, cross_model, is_cross,
};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::keep::KeepGrid;
use naves_core::objects::{ObjectId, Override, PinnedEdit, PlacedObject};
use naves_core::project::Project;
use naves_core::surround::{KeepKind, KeptShape, Outline, Surroundings};
use naves_formats::osm::{Node, OsmData};

const MAP: f64 = 1024.0;
const CELL: f64 = 2.0;
/// The flat ground of a map on which nothing rises.
const FLAT: f64 = 500.0;

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// A node of the fixture: its id, its place in map metres and its tags.
type Mapped = (i64, (f64, f64), BTreeMap<String, String>);

struct World {
    project: Project,
    heightmap: Heightmap,
    surroundings: Surroundings,
    nodes: Vec<Mapped>,
}

impl World {
    /// Flat ground at [`FLAT`] on a map of [`MAP`].
    fn new() -> World {
        World::sized(MAP, CELL)
    }

    /// Flat ground at [`FLAT`] on a map of `map_m` metres with `cell_m` metre cells.
    fn sized(map_m: f64, cell_m: f64) -> World {
        let mut project = Project::new("crosses", 47.55, 12.975, map_m);
        project.scale.horizontal = 1.0;
        project.scale.height = 1.0;
        let cells = (map_m / cell_m).round() as u32;
        World {
            project,
            heightmap: terrain(cells, cell_m, |_, _| FLAT),
            surroundings: Surroundings::default(),
            nodes: Vec::new(),
        }
    }

    fn set_terrain(&mut self, h: impl Fn(f64, f64) -> f64) {
        let cells = self.heightmap.size;
        let cell = f64::from(self.heightmap.cell_m);
        self.heightmap = terrain(cells, cell, h);
    }

    /// A cone that rises `slope` metres per metre towards `top` at `at`, flat at `floor`.
    fn cone(&mut self, top: f64, slope: f64, at: (f64, f64), floor: f64) {
        let rise = top - floor;
        self.set_terrain(move |x, y| floor + (rise - slope * (x - at.0).hypot(y - at.1)).max(0.0));
    }

    /// The highest of several cones.
    fn cones(&mut self, cones: &[(f64, f64, f64)], slope: f64) {
        let own: Vec<(f64, f64, f64)> = cones.to_vec();
        self.set_terrain(move |x, y| {
            own.iter()
                .map(|&(top, east, north)| top - slope * (x - east).hypot(y - north))
                .fold(f64::NEG_INFINITY, f64::max)
        });
    }

    fn node(&mut self, id: i64, at: (f64, f64), tags: BTreeMap<String, String>) {
        self.nodes.push((id, at, tags));
    }

    fn simple(&mut self, id: i64, at: (f64, f64), pairs: &[(&str, &str)]) {
        self.node(id, at, tags(pairs));
    }

    /// A road or a path along `line`, `half_m` metres from its middle.
    fn way(&mut self, kind: KeepKind, line: &[(f64, f64)], half_m: f64) {
        self.surroundings.kept.push(KeptShape {
            kind,
            outline: Outline::Strip {
                line: line.to_vec(),
                half_m,
            },
            trees_m: 0.0,
            bushes_m: 0.0,
            crown_air_m: None,
            way: None,
        });
    }

    fn built(&self) -> CrossBuilt {
        self.built_with(&[])
    }

    fn built_with(&self, edits: &[PinnedEdit]) -> CrossBuilt {
        let frame = MapGeo::new(&self.project).expect("a frame");
        let mut data = OsmData::default();
        for (id, at, tags) in &self.nodes {
            let (lat, lon) = frame.to_geo(at.0, at.1).expect("a place of the map");
            data.nodes.insert(
                *id,
                Node {
                    id: *id,
                    lat,
                    lon,
                    tags: tags.clone(),
                },
            );
        }
        let input = CrossInput {
            project: &self.project,
            osm: Some(&data),
            frame: &frame,
            heightmap: &self.heightmap,
            surroundings: &self.surroundings,
            edits,
            stones: true,
            models: naves_core::crosses::Models::ALL,
        };
        build(&input)
    }
}

/// A heightmap of `cells` x `cells` of `cell_m` metres with the height of the function `h`.
fn terrain(cells: u32, cell_m: f64, h: impl Fn(f64, f64) -> f64) -> Heightmap {
    Heightmap {
        size: cells,
        cell_m: cell_m as f32,
        h: (0..cells)
            .flat_map(|row| (0..cells).map(move |col| (col, row)))
            .map(|(col, row)| h(f64::from(col) * cell_m, f64::from(row) * cell_m) as f32)
            .collect(),
    }
}

/// The crosses of `built`, in the order of the build.
fn crosses_of(built: &CrossBuilt) -> Vec<&PlacedObject> {
    built
        .objects
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.slot == 0))
        .collect()
}

/// The stones at the feet of the crosses of `built`.
fn stones_of(built: &CrossBuilt) -> Vec<&PlacedObject> {
    built
        .objects
        .objects
        .iter()
        .filter(|o| o.id.as_ref().is_some_and(|id| id.slot > 0))
        .collect()
}

/// How tall `object` stands, from its model and its scale.
fn height_of(object: &PlacedObject) -> f64 {
    let model = cross_model(&object.model).expect("a cross model");
    let (bottom, top) = (model.shape.min[1], model.shape.max[1]);
    (top - bottom) * object.scale
}

/// The distance of `p` from the edge of the strip `line` of `half_m`.
fn off_the_way(at: (f64, f64), line: &[(f64, f64)], half_m: f64) -> f64 {
    let mut best = f64::INFINITY;
    for pair in line.windows(2) {
        let [from, to] = pair else { continue };
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx * dx + dy * dy;
        let along = if length > 0.0 {
            (((at.0 - from.0) * dx + (at.1 - from.1) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let away = (at.0 - from.0 - along * dx).hypot(at.1 - from.1 - along * dy);
        best = best.min(away);
    }
    best - half_m
}

fn near(found: f64, expected: f64, tolerance: f64) -> bool {
    // a value that is no number is near nothing
    (found - expected).abs() <= tolerance
}

// --- which summits get a cross -------------------------------------------------------------------------------------

#[test]
fn a_summit_that_says_yes_gets_a_cross_and_one_that_says_no_none() {
    let mut world = World::new();
    world.simple(
        1,
        (300.0, 300.0),
        &[
            ("natural", "peak"),
            ("name", "Yes"),
            ("summit:cross", "yes"),
        ],
    );
    world.simple(
        2,
        (700.0, 700.0),
        &[("natural", "peak"), ("name", "No"), ("summit:cross", "no")],
    );
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.objects.objects);
    let id = crosses[0].id.clone().expect("an id");
    assert_eq!(id.preset, CROSS_PRESET);
    assert_eq!(id.feature, "node/1");
    assert_eq!(built.report.summit_shown, 1);
    assert_eq!(built.report.summit_assumed, 0);
    assert_eq!(built.report.left_out, 0);
}

#[test]
fn four_summits_with_a_cross_are_not_enough_to_assume_any() {
    let mut world = World::sized(4096.0, 8.0);
    // four summits the data shows a cross on, and one that says nothing
    let places = [
        (500.0, 500.0),
        (1500.0, 500.0),
        (2500.0, 500.0),
        (3500.0, 500.0),
        (2000.0, 2500.0),
    ];
    world.cones(&places.map(|(east, north)| (1500.0, east, north)), 0.2);
    for (k, at) in places.iter().enumerate() {
        if k < 4 {
            world.simple(
                10 + i64::try_from(k).unwrap(),
                *at,
                &[
                    ("natural", "peak"),
                    ("name", "Summit"),
                    ("summit:cross", "yes"),
                ],
            );
        } else {
            world.simple(
                10 + i64::try_from(k).unwrap(),
                *at,
                &[("natural", "peak"), ("name", "Nothing")],
            );
        }
    }
    let built = world.built();
    assert_eq!(built.report.summit_shown, 4, "{:?}", built.report);
    assert_eq!(built.report.summit_assumed, 0, "{:?}", built.report);
}

#[test]
fn five_summits_and_a_tenth_of_the_named_ones_make_crosses_common() {
    let spaced = |k: usize| {
        let col = k % 8;
        let row = k / 8;
        (
            300.0 + 450.0 * f64::from(u32::try_from(col).unwrap()),
            300.0 + 450.0 * f64::from(u32::try_from(row).unwrap()),
        )
    };
    // five summits with a cross of 60 named ones: 8.3 % is not a tenth
    let mut world = World::sized(4096.0, 8.0);
    let mut cones = Vec::new();
    for k in 0..60 {
        cones.push((1500.0, spaced(k).0, spaced(k).1));
    }
    world.cones(&cones, 0.2);
    for k in 0..60 {
        let extra: &[(&str, &str)] = if k < 5 {
            &[("summit:cross", "yes")]
        } else {
            &[]
        };
        world.simple(
            i64::try_from(k).unwrap(),
            spaced(k),
            &[&[("natural", "peak"), ("name", "Summit")][..], extra].concat(),
        );
    }
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(built.report.summit_assumed, 0, "{:?}", built.report);

    // a tenth of them: the same five of 50 named summits are common, and every prominent one that says nothing gets one
    let mut world = World::sized(4096.0, 8.0);
    world.cones(&cones, 0.2);
    for k in 0..50 {
        let extra: &[(&str, &str)] = if k < 5 {
            &[("summit:cross", "yes")]
        } else {
            &[]
        };
        world.simple(
            i64::try_from(k).unwrap(),
            spaced(k),
            &[&[("natural", "peak"), ("name", "Summit")][..], extra].concat(),
        );
    }
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(built.report.summit_assumed, 45, "{:?}", built.report);
}

/// A map on which crosses are common: five summits far apart show one, and `extra` more say nothing.
fn common_crosses(extra: &[(i64, (f64, f64), f64, f64)]) -> World {
    let mut world = World::sized(4096.0, 8.0);
    let shown = [
        (400.0, 400.0),
        (1400.0, 400.0),
        (2400.0, 400.0),
        (3400.0, 400.0),
        (3400.0, 3000.0),
    ];
    let mut cones: Vec<(f64, f64, f64)> = shown
        .iter()
        .map(|&(east, north)| (1500.0, east, north))
        .collect();
    for (_, (east, north), top, _) in extra {
        cones.push((*top, *east, *north));
    }
    world.cones(&cones, 0.2);
    for (k, at) in shown.iter().enumerate() {
        world.simple(
            i64::try_from(k).unwrap() + 1,
            *at,
            &[
                ("natural", "peak"),
                ("name", "Summit"),
                ("summit:cross", "yes"),
            ],
        );
    }
    for (id, at, _, slope) in extra {
        // a gentler slope makes the ground around the summit fall away by less than 30 m
        if *slope < 0.2 {
            let own = world.heightmap.size;
            let cell = f64::from(world.heightmap.cell_m);
            world.heightmap = terrain(own, cell, |x, y| {
                let peak = 1500.0 - *slope * (x - at.0).hypot(y - at.1);
                let far = shown
                    .iter()
                    .map(|&(east, north)| 1500.0 - 0.2 * (x - east).hypot(y - north))
                    .fold(f64::NEG_INFINITY, f64::max);
                peak.max(far.min(FLAT + 100.0))
            });
        }
        world.simple(*id, *at, &[("natural", "peak"), ("name", "Summit")]);
    }
    world
}

#[test]
fn a_summit_without_a_name_gets_no_cross_that_the_data_does_not_show() {
    let mut world = common_crosses(&[(10, (2000.0, 2000.0), 1600.0, 0.2)]);
    // the same summit, without a name
    let unnamed: Vec<Mapped> = world
        .nodes
        .iter()
        .filter(|(id, _, _)| *id == 10)
        .map(|(id, at, _)| (*id, *at, tags(&[("natural", "peak")])))
        .collect();
    world.nodes.retain(|(id, _, _)| *id != 10);
    world.nodes.extend(unnamed);
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(
        built.report.summit_assumed, 0,
        "a summit without a name gets none: {:?}",
        built.report
    );
}

#[test]
fn a_summit_that_is_not_prominent_gets_no_cross_that_the_data_does_not_show() {
    // 15 m over the ring of 300 m is not the 30 m a summit of this map needs
    let world = common_crosses(&[(10, (2000.0, 2000.0), 1600.0, 0.05)]);
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(
        built.report.summit_assumed, 0,
        "a summit that stands 15 m over its ring gets none: {:?}",
        built.report
    );
}

#[test]
fn a_cross_point_beside_a_summit_is_that_summit_s_cross() {
    let mut world = World::new();
    world.simple(1, (500.0, 500.0), &[("natural", "peak")]);
    // 90 m real from the summit: its cross
    world.simple(2, (500.0, 590.0), &[("man_made", "cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.objects.objects);
    let id = crosses[0].id.clone().expect("an id");
    assert_eq!(
        id.feature, "node/1",
        "the cross of the summit, not one of its own"
    );
    // 200 m away: a cross of its own
    let mut far = World::new();
    far.simple(1, (500.0, 500.0), &[("natural", "peak")]);
    far.simple(2, (500.0, 700.0), &[("man_made", "cross")]);
    let built = far.built();
    let mut ids: Vec<String> = crosses_of(&built)
        .iter()
        .filter_map(|o| o.id.as_ref().map(|id| id.feature.clone()))
        .collect();
    ids.sort();
    assert_eq!(ids, ["node/2"], "{:?}", built.objects.objects);
}

#[test]
fn a_cross_point_at_a_summit_that_says_no_stands_on_its_own() {
    let mut world = World::new();
    world.simple(
        1,
        (500.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "no")],
    );
    world.simple(2, (500.0, 560.0), &[("man_made", "cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.objects.objects);
    let id = crosses[0].id.clone().expect("an id");
    assert_eq!(id.feature, "node/2");
    // and it stands at its own place, not at the summit's
    assert!(
        near(crosses[0].y, 560.0, 2.0),
        "{:?} is not at its own place",
        (crosses[0].x, crosses[0].y)
    );
}

#[test]
fn of_two_summits_near_each_other_only_the_higher_gets_an_assumed_cross() {
    // crosses are common here: five summits far apart show one
    let mut world = World::sized(4096.0, 8.0);
    let shown = [
        (400.0, 400.0),
        (1400.0, 400.0),
        (2400.0, 400.0),
        (3400.0, 400.0),
        (3400.0, 3000.0),
    ];
    let mut cones: Vec<(f64, f64, f64)> = shown
        .iter()
        .map(|&(east, north)| (1500.0, east, north))
        .collect();
    // two summits 200 m apart, the west one higher
    cones.push((1600.0, 2000.0, 2000.0));
    cones.push((1500.0, 2200.0, 2000.0));
    world.cones(&cones, 0.2);
    for (k, at) in shown.iter().enumerate() {
        world.simple(
            i64::try_from(k).unwrap() + 1,
            *at,
            &[
                ("natural", "peak"),
                ("name", "Summit"),
                ("summit:cross", "yes"),
            ],
        );
    }
    world.simple(
        10,
        (2000.0, 2000.0),
        &[("natural", "peak"), ("name", "West")],
    );
    world.simple(
        11,
        (2200.0, 2000.0),
        &[("natural", "peak"), ("name", "East")],
    );
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(built.report.summit_assumed, 1, "{:?}", built.report);
    let ours: Vec<&PlacedObject> = crosses_of(&built)
        .into_iter()
        .filter(|o| {
            o.id.as_ref()
                .is_some_and(|id| id.feature == "node/10" || id.feature == "node/11")
        })
        .collect();
    assert_eq!(ours.len(), 1, "{:?}", built.objects.objects);
    let id = ours[0].id.clone().expect("an id");
    assert_eq!(id.feature, "node/10", "the higher of the two");
}

#[test]
fn a_summit_beside_one_that_shows_a_cross_gets_no_assumed_one() {
    // 200 m beside a summit whose cross the data shows, and higher than it
    let mut world = common_crosses(&[(10, (1600.0, 400.0), 1520.0, 0.2)]);
    world.simple(
        11,
        (2400.0, 2200.0),
        &[("natural", "peak"), ("name", "Flat")],
    );
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(built.report.summit_assumed, 0, "{:?}", built.report);
}

// --- where a cross stands ------------------------------------------------------------------------------------------

#[test]
fn the_highest_place_within_sixty_metres_is_taken() {
    let mut world = World::sized(MAP, CELL);
    world.cone(700.0, 0.2, (520.0, 500.0), FLAT);
    world.simple(
        1,
        (550.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let at = (crosses[0].x, crosses[0].y);
    // the top of the cone, within a cell
    assert!(
        (at.0 - 520.0).hypot(at.1 - 500.0) <= CELL,
        "{at:?} is not the highest place"
    );
}

#[test]
fn a_road_on_the_highest_place_is_avoided() {
    let mut world = World::sized(MAP, CELL);
    world.cone(700.0, 0.2, (520.0, 500.0), FLAT);
    world.simple(
        1,
        (520.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    // a road of 6 m right over the top
    let road = [(500.0, 470.0), (500.0, 540.0)];
    world.way(KeepKind::Road, &[(470.0, 500.0), (560.0, 500.0)], 3.0);
    let _ = road;
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let at = (crosses[0].x, crosses[0].y);
    assert!(
        off_the_way(at, &[(470.0, 500.0), (560.0, 500.0)], 3.0) >= 4.0,
        "{at:?} stands on the road"
    );
    // and the stone at its foot keeps the same distance
    for stone in stones_of(&built) {
        assert!(off_the_way((stone.x, stone.y), &[(470.0, 500.0), (560.0, 500.0)], 3.0) >= 4.0);
    }
}

#[test]
fn a_cross_point_of_its_own_stays_where_it_is_mapped() {
    let mut world = World::sized(MAP, CELL);
    // on a slope, far from the top
    world.cone(900.0, 0.5, (520.0, 500.0), FLAT);
    world.simple(1, (301.0, 500.0), &[("man_made", "cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!((crosses.len(), built.report.left_out), (1, 0));
    let off = (crosses[0].x - 301.0).hypot(crosses[0].y - 500.0);
    assert!(off < 0.01, "{off} m from its place");
    // where a road lies over it, the nearest free place is taken and not the highest
    world.way(KeepKind::Road, &[(301.0, 300.0), (301.0, 700.0)], 3.0);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let off = (crosses[0].x - 301.0).hypot(crosses[0].y - 500.0);
    assert!((7.0..14.0).contains(&off), "{off} m from its place");
}

#[test]
fn a_summit_cross_does_not_stand_on_the_path_to_the_top() {
    let mut world = World::sized(MAP, CELL);
    world.cone(700.0, 0.2, (520.0, 500.0), FLAT);
    world.simple(
        1,
        (520.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let path = [(400.0, 500.0), (640.0, 500.0)];
    world.way(KeepKind::Path, &path, 1.0);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let off = off_the_way((crosses[0].x, crosses[0].y), &path, 1.0);
    assert!((0.0..10.0).contains(&off), "{off} m beside the path");
}

#[test]
fn a_cross_that_finds_no_free_place_is_left_out_and_counted() {
    let mut world = World::sized(MAP, CELL);
    // the ground is water all around
    world.surroundings.kept.push(KeptShape {
        kind: KeepKind::WaterBank,
        outline: Outline::Ring {
            outer: vec![
                (100.0, 100.0),
                (900.0, 100.0),
                (900.0, 900.0),
                (100.0, 900.0),
            ],
            holes: Vec::new(),
        },
        trees_m: 0.0,
        bushes_m: 0.0,
        crown_air_m: None,
        way: None,
    });
    world.simple(
        1,
        (500.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let built = world.built();
    assert!(crosses_of(&built).is_empty(), "{:?}", built.objects.objects);
    assert_eq!(built.report.left_out, 1, "{:?}", built.report);
}

// --- how big a cross is --------------------------------------------------------------------------------------------

#[test]
fn the_height_tag_is_read_and_a_cross_is_never_under_two_metres() {
    for (given, expected) in [
        ("4", Some(4.0)),
        ("4 m", Some(4.0)),
        ("1", Some(2.0)),
        ("abc", None),
        ("-1", None),
        ("1000", None),
    ] {
        let mut world = World::new();
        world.simple(
            1,
            (500.0, 500.0),
            &[
                ("natural", "peak"),
                ("summit:cross", "yes"),
                ("height", given),
            ],
        );
        let built = world.built();
        let crosses = crosses_of(&built);
        assert_eq!(crosses.len(), 1, "{given}: {:?}", built.report);
        let height = height_of(crosses[0]);
        match expected {
            Some(want) => assert!(near(height, want, 1e-6), "{given}: {height} is not {want}"),
            None => assert!(
                (2.0..=3.0).contains(&height),
                "{given}: {height} is not a seeded 2 to 3 m"
            ),
        }
    }
    // the map's height scale comes on top
    let mut world = World::new();
    world.project.scale.height = 1.5;
    world.simple(
        1,
        (500.0, 500.0),
        &[
            ("natural", "peak"),
            ("summit:cross", "yes"),
            ("height", "4"),
        ],
    );
    let built = world.built();
    let crosses = crosses_of(&built);
    assert!(
        near(height_of(crosses[0]), 6.0, 1e-6),
        "{}",
        height_of(crosses[0])
    );
}

#[test]
fn the_highest_summits_get_the_tall_crosses() {
    // ten named summits, the five lower ones with a cross of the data, so that crosses are common; every one of them
    // stands 175 m over its ring, but only the highest tenth of the ten is to get the tall cross
    let mut world = World::sized(4096.0, 8.0);
    let mut cones = Vec::new();
    for k in 0..10 {
        let col = k % 4;
        let row = k / 4;
        let top =
            if k < 5 { 2500.0 } else { 2000.0 } - 100.0 * f64::from(u32::try_from(k % 5).unwrap());
        cones.push((
            top,
            600.0 + 900.0 * f64::from(u32::try_from(col).unwrap()),
            600.0 + 1200.0 * f64::from(u32::try_from(row).unwrap()),
        ));
    }
    world.cones(&cones, 0.6);
    for (k, (_, east, north)) in cones.iter().enumerate() {
        let extra: &[(&str, &str)] = if k < 5 {
            &[("summit:cross", "yes")]
        } else {
            &[]
        };
        world.simple(
            i64::try_from(k).unwrap(),
            (*east, *north),
            &[&[("natural", "peak"), ("name", "Summit")][..], extra].concat(),
        );
    }
    let built = world.built();
    assert_eq!(built.report.summit_shown, 5, "{:?}", built.report);
    assert_eq!(built.report.summit_assumed, 5, "{:?}", built.report);
    for object in crosses_of(&built) {
        let number = object
            .id
            .as_ref()
            .and_then(|id| id.feature.strip_prefix("node/"))
            .and_then(|n| n.parse::<i64>().ok())
            .expect("a mapped summit");
        let height = height_of(object);
        if number == 0 {
            // the highest of the named summits: 4 to 4.5 m
            assert!(
                (4.0..=4.5).contains(&height),
                "{height} is not a tall cross for the summit {number}"
            );
        } else {
            assert!(
                (2.0..=3.0).contains(&height),
                "{height} for the summit {number}"
            );
        }
    }
}

// --- wayside crosses and shrines -----------------------------------------------------------------------------------

#[test]
fn a_wayside_cross_on_a_road_moves_beside_it_and_faces_it() {
    let mut world = World::new();
    world.way(KeepKind::Road, &[(200.0, 500.0), (800.0, 500.0)], 3.0);
    world.simple(1, (500.0, 500.0), &[("historic", "wayside_cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let object = crosses[0];
    let at = (object.x, object.y);
    // 1.5 m beside the edge of the 6 m road
    assert!(
        near(
            off_the_way(at, &[(200.0, 500.0), (800.0, 500.0)], 3.0),
            1.5,
            1e-6
        ),
        "{at:?} is {} m beside the road",
        off_the_way(at, &[(200.0, 500.0), (800.0, 500.0)], 3.0)
    );
    // and it faces the road: its face is the model's z axis
    let (sin, cos) = (object.yaw.sin(), object.yaw.cos());
    let to_road = (500.0 - at.0, 500.0 - at.1);
    let length = to_road.0.hypot(to_road.1);
    assert!(
        (sin * to_road.0 / length + cos * to_road.1 / length) > 0.99,
        "yaw {} does not face the road",
        object.yaw
    );
    assert_eq!(
        height_of(object),
        cross_model(&object.model).expect("a model").height()
    );
    assert_eq!(built.report.wayside_cross, 1, "{:?}", built.report);
}

#[test]
fn a_wayside_shrine_beside_the_road_keeps_its_place() {
    let mut world = World::new();
    world.way(KeepKind::Path, &[(200.0, 500.0), (800.0, 500.0)], 0.5);
    world.simple(1, (500.0, 504.0), &[("historic", "wayside_shrine")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let at = (crosses[0].x, crosses[0].y);
    assert!(
        near(at.0, 500.0, 1e-6) && near(at.1, 504.0, 1e-6),
        "{at:?} moved"
    );
    assert_eq!(built.report.wayside_shrine, 1, "{:?}", built.report);
    // it faces the path it stands beside
    let to_path = (500.0 - at.0, 500.0 - at.1);
    let (sin, cos) = (crosses[0].yaw.sin(), crosses[0].yaw.cos());
    let length = to_path.0.hypot(to_path.1);
    assert!((sin * to_path.0 / length + cos * to_path.1 / length) > 0.99);
}

#[test]
fn a_wayside_cross_that_cannot_step_beside_the_road_is_left_out() {
    let mut world = World::new();
    // a 40 m wide road: beside it is more than 15 m from the mapped place
    world.way(KeepKind::Road, &[(200.0, 500.0), (800.0, 500.0)], 20.0);
    world.simple(1, (500.0, 500.0), &[("historic", "wayside_cross")]);
    let built = world.built();
    assert!(crosses_of(&built).is_empty(), "{:?}", built.objects.objects);
    assert_eq!(built.report.left_out, 1, "{:?}", built.report);
}

#[test]
fn a_wayside_cross_does_not_step_from_one_road_onto_another() {
    let mut world = World::new();
    world.way(KeepKind::Road, &[(200.0, 500.0), (800.0, 500.0)], 3.0);
    // it stands north of the middle, and there runs a railway beside the road
    world.way(KeepKind::RailBed, &[(200.0, 506.0), (800.0, 506.0)], 2.5);
    world.simple(1, (500.0, 501.0), &[("historic", "wayside_cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    // so it steps to the other side
    assert!(near(crosses[0].y, 495.5, 0.1), "{}", crosses[0].y);
}

#[test]
fn a_wayside_cross_at_a_fork_stands_between_the_roads() {
    let mut world = World::new();
    let through = [(200.0, 500.0), (800.0, 500.0)];
    // another road leaves the through road both ways just where the cross would stand beside it
    let side = [(500.0, 400.0), (500.0, 600.0)];
    world.way(KeepKind::Road, &through, 3.0);
    world.way(KeepKind::Road, &side, 2.5);
    world.simple(1, (500.2, 501.0), &[("historic", "wayside_cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    let at = (crosses[0].x, crosses[0].y);
    for (line, half) in [(through, 3.0), (side, 2.5)] {
        let off = off_the_way(at, &line, half);
        assert!((1.4..4.0).contains(&off), "{at:?} is {off} m off {line:?}");
    }
}

#[test]
fn a_wayside_cross_drawn_as_a_building_is_not_ours() {
    let mut world = World::new();
    world.simple(
        1,
        (500.0, 500.0),
        &[
            ("historic", "wayside_shrine"),
            ("building", "chapel"),
            ("man_made", "cross"),
        ],
    );
    let built = world.built();
    assert!(crosses_of(&built).is_empty(), "{:?}", built.objects.objects);
    assert_eq!(built.report.left_out, 0, "{:?}", built.report);
}

// --- the ground around a cross -------------------------------------------------------------------------------------

#[test]
fn plants_and_rocks_keep_three_metres_off_a_cross() {
    let mut world = World::new();
    world.cone(700.0, 0.2, (520.0, 500.0), FLAT);
    world.simple(
        1,
        (520.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let built = world.built();
    let crosses = crosses_of(&built);
    let at = (crosses[0].x, crosses[0].y);
    let cross: Vec<&KeptShape> = built
        .kept
        .iter()
        .filter(|shape| shape.kind == KeepKind::Cross)
        .collect();
    assert_eq!(cross.len(), 1, "{:?}", built.kept);
    assert_eq!(cross[0].trees_m, 3.0);
    assert_eq!(cross[0].bushes_m, 3.0);
    // what the plants ask: 2 m away is not free, 4 m away is
    let grid = KeepGrid::new(MAP, &built.kept);
    let blocked = |d: f64| {
        grid.blocked_at((at.0 + d, at.1), |kind| {
            (kind == KeepKind::Cross).then_some(3.0)
        })
    };
    assert!(blocked(2.0), "a plant 2 m from the cross is not kept off");
    assert!(!blocked(4.0), "a plant 4 m from the cross is kept off");
}

#[test]
fn plants_keep_off_a_cross_where_the_user_put_it() {
    let mut world = World::new();
    world.simple(
        1,
        (500.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let first = world.built();
    let cross = crosses_of(&first)[0].clone();
    let with = |edit: Override| {
        world.built_with(&[PinnedEdit {
            id: cross.id.clone().expect("an id"),
            edit,
            generated_model: cross.model.clone(),
            generated_at: (cross.x, cross.y),
            generated_yaw: cross.yaw,
        }])
    };
    let moved = with(Override::Moved {
        x: 600.0,
        y: 620.0,
        yaw: 0.0,
    });
    let kept = |built: &CrossBuilt, at: (f64, f64)| {
        KeepGrid::new(MAP, &built.kept)
            .blocked_at(at, |kind| (kind == KeepKind::Cross).then_some(3.0))
    };
    assert!(kept(&first, (cross.x + 1.0, cross.y)));
    assert!(kept(&moved, (601.0, 620.0)), "its new place");
    assert!(!kept(&moved, (cross.x + 1.0, cross.y)), "its old place");
    assert_eq!(with(Override::Deleted).kept, [] as [KeptShape; 0]);
}

#[test]
fn stones_stand_at_the_foot_of_a_cross_but_not_without_the_rock_stage() {
    let mut world = World::new();
    world.simple(
        1,
        (500.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let built = world.built();
    let at_feet = stones_of(&built);
    assert!(
        (2..=4).contains(&at_feet.len()),
        "{} stones at the foot",
        at_feet.len()
    );
    let cross = crosses_of(&built)[0];
    for stone in &at_feet {
        let away = (stone.x - cross.x).hypot(stone.y - cross.y);
        assert!(away <= 3.0, "a stone {away} m from the cross");
        assert!(
            cross_model(&stone.model).is_some()
                || naves_core::rocks::rock_model(&stone.model).is_some(),
            "{} is no stone of the rock stage",
            stone.model
        );
    }
    assert_eq!(built.report.stones, at_feet.len());
    // the rocks off: the crosses stand without their stones
    let frame = MapGeo::new(&world.project).expect("a frame");
    let mut data = OsmData::default();
    for (id, at, tags) in &world.nodes {
        let (lat, lon) = frame.to_geo(at.0, at.1).expect("a place");
        data.nodes.insert(
            *id,
            Node {
                id: *id,
                lat,
                lon,
                tags: tags.clone(),
            },
        );
    }
    let input = CrossInput {
        project: &world.project,
        osm: Some(&data),
        frame: &frame,
        heightmap: &world.heightmap,
        surroundings: &world.surroundings,
        edits: &[],
        stones: false,
        models: naves_core::crosses::Models::ALL,
    };
    let built = build(&input);
    assert!(stones_of(&built).is_empty(), "{:?}", built.objects.objects);
    assert_eq!(crosses_of(&built).len(), 1);
}

// --- the same input, the same output -------------------------------------------------------------------------------

#[test]
fn the_same_input_gives_the_same_output() {
    let mut world = World::new();
    world.cone(700.0, 0.2, (520.0, 500.0), FLAT);
    world.simple(
        1,
        (520.0, 500.0),
        &[
            ("natural", "peak"),
            ("summit:cross", "yes"),
            ("height", "2.5"),
        ],
    );
    world.simple(2, (300.0, 700.0), &[("historic", "wayside_cross")]);
    world.simple(3, (700.0, 300.0), &[("historic", "wayside_shrine")]);
    world.way(KeepKind::Path, &[(250.0, 750.0), (350.0, 700.0)], 1.0);
    let text = |built: &CrossBuilt| {
        built
            .objects
            .objects
            .iter()
            .map(|o| {
                format!(
                    "{} {} {} {} {}",
                    o.model,
                    o.id.as_ref().map(ToString::to_string).unwrap_or_default(),
                    o.x,
                    o.y,
                    o.yaw
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let once = world.built();
    let twice = world.built();
    assert_eq!(text(&once), text(&twice));
    assert!(crosses_of(&once).len() >= 2, "{:?}", once.report);
    // and a cross is one of ours
    let id: &ObjectId = once.objects.objects[0].id.as_ref().expect("an id");
    assert!(is_cross(id));
    assert!(!is_cross(&ObjectId {
        preset: "rock".to_string(),
        feature: "stone:1:1".to_string(),
        slot: 0,
    }));
    // a cross is as tall as its model and its scale say
    assert!(
        near(SUMMIT_CROSS.height(), 0.87322, 1e-5),
        "{}",
        SUMMIT_CROSS.height()
    );
}

// --- crosses beside other things -----------------------------------------------------------------------------------

/// The corners of `object` on the ground, by the box of its model.
fn corners(object: &PlacedObject) -> [(f64, f64); 4] {
    let model = cross_model(&object.model).expect("a cross model");
    (model.shape).outline((object.x, object.y), object.yaw, object.scale)
}

#[test]
fn two_summits_that_share_a_top_do_not_share_a_place() {
    let mut world = World::new();
    world.cone(700.0, 0.2, (510.0, 500.0), FLAT);
    for (id, east) in [(1, 500.0), (2, 520.0)] {
        world.simple(
            id,
            (east, 500.0),
            &[("natural", "peak"), ("summit:cross", "yes")],
        );
    }
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 2, "{:?}", built.report);
    let apart = (crosses[0].x - crosses[1].x).hypot(crosses[0].y - crosses[1].y);
    assert!(apart >= 4.0, "{apart} m apart");
}

#[test]
fn a_wayside_cross_does_not_reach_onto_a_railway() {
    let road = [(200.0, 500.0), (800.0, 500.0)];
    // its middle is off both, but the railway's edge is 0.1 m from it, so that its plinth would stand on the bed
    let mut world = World::new();
    world.way(KeepKind::Road, &road, 3.0);
    let rail = [(200.0, 507.0), (800.0, 507.0)];
    world.way(KeepKind::RailBed, &rail, 2.4);
    world.simple(1, (500.0, 501.0), &[("historic", "wayside_cross")]);
    // and one that is mapped on the bed, beside the road
    world.simple(2, (600.0, 506.0), &[("historic", "wayside_shrine")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 2, "{:?}", built.report);
    for cross in crosses {
        for corner in corners(cross) {
            assert!(off_the_way(corner, &road, 3.0) > 0.0, "{cross:?}");
            assert!(off_the_way(corner, &rail, 2.4) > 0.0, "{cross:?}");
        }
    }
}

#[test]
fn a_wayside_cross_in_a_building_is_left_out_and_one_at_its_wall_steps_off_it() {
    let mut world = World::new();
    world.surroundings.kept.push(KeptShape {
        kind: KeepKind::Building,
        outline: Outline::Ring {
            outer: vec![
                (500.0, 500.0),
                (520.0, 500.0),
                (520.0, 520.0),
                (500.0, 520.0),
            ],
            holes: Vec::new(),
        },
        trees_m: 0.0,
        bushes_m: 0.0,
        crown_air_m: None,
        way: None,
    });
    world.simple(1, (510.0, 510.0), &[("historic", "wayside_cross")]);
    world.simple(2, (499.8, 510.0), &[("historic", "wayside_shrine")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.objects.objects);
    assert_eq!(built.report.left_out, 1);
    assert!(
        corners(crosses[0]).iter().all(|&(east, _)| east < 500.0),
        "{:?}",
        crosses[0]
    );
    // 1.5 m or more off the wall, in steps of a metre from its mapped place
    assert!((497.5..=498.5).contains(&crosses[0].x), "{:?}", crosses[0]);
}

#[test]
fn a_summit_that_is_a_cross_itself_has_one() {
    let mut world = World::new();
    world.simple(
        1,
        (300.0, 500.0),
        &[("natural", "peak"), ("man_made", "cross")],
    );
    // and one that says no has none
    world.simple(
        2,
        (700.0, 500.0),
        &[
            ("natural", "peak"),
            ("man_made", "cross"),
            ("summit:cross", "no"),
        ],
    );
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    assert!(near(crosses[0].x, 300.0, 61.0));
    assert_eq!(built.report.summit_shown, 1);
}

#[test]
fn a_cross_that_is_also_a_wayside_cross_is_one_away_from_the_summits() {
    let both = [("man_made", "cross"), ("historic", "wayside_cross")];
    let mut world = World::new();
    world.simple(1, (500.0, 500.0), &both);
    let built = world.built();
    assert_eq!(built.report.wayside_cross, 1, "{:?}", built.report);
    assert_ne!(crosses_of(&built)[0].model, SUMMIT_CROSS.path);
    // beside a summit it is the summit's
    world.simple(2, (560.0, 500.0), &[("natural", "peak")]);
    let built = world.built();
    assert_eq!(crosses_of(&built).len(), 1, "{:?}", built.report);
    assert_eq!(built.report.summit_shown, 1, "{:?}", built.report);
}

// --- the user's edits ----------------------------------------------------------------------------------------------

/// An edit of the preset `preset` of the object of `feature`, which was a summit's cross at `at`.
fn edit_at(preset: &str, feature: &str, at: (f64, f64), edit: Override) -> PinnedEdit {
    PinnedEdit {
        id: ObjectId {
            preset: preset.to_owned(),
            feature: feature.to_owned(),
            slot: 0,
        },
        edit,
        generated_model: SUMMIT_CROSS.path.to_owned(),
        generated_at: at,
        generated_yaw: 0.0,
    }
}

#[test]
fn an_edit_of_another_preset_takes_no_cross() {
    let mut world = World::new();
    world.simple(
        1,
        (500.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let cross = crosses_of(&world.built())[0].clone();
    let other = edit_at("tree", "node/9", (cross.x, cross.y), Override::Deleted);
    let built = world.built_with(&[other]);
    assert_eq!(crosses_of(&built).len(), 1);
    assert_eq!(built.edited.orphans, []);
}

#[test]
fn moved_crosses_that_lost_their_summit_keep_their_ids_and_stand_two_metres_tall() {
    let world = World::new();
    let to = Override::Moved {
        x: 600.0,
        y: 600.0,
        yaw: 0.0,
    };
    // both moved to one place, and a deletion between them that leaves nothing
    let edits = [
        edit_at("cross", "node/1", (300.0, 300.0), to.clone()),
        edit_at("cross", "node/2", (400.0, 300.0), Override::Deleted),
        edit_at("cross", "node/3", (500.0, 300.0), to),
    ];
    let built = world.built_with(&edits);
    let crosses = crosses_of(&built);
    let features: Vec<&str> = crosses
        .iter()
        .filter_map(|c| c.id.as_ref().map(|id| id.feature.as_str()))
        .collect();
    assert_eq!(features, ["node/1", "node/3"]);
    for cross in crosses {
        assert!(near(height_of(cross), 2.0, 1e-9), "{}", height_of(cross));
    }
}

#[test]
fn plants_keep_off_the_whole_model_the_user_put_in_the_place_of_a_cross() {
    let mut world = World::new();
    world.simple(
        1,
        (500.0, 500.0),
        &[("natural", "peak"), ("summit:cross", "yes")],
    );
    let cross = crosses_of(&world.built())[0].clone();
    let shack = "dz\\structures\\residential\\misc\\misc_feedshack.p3d";
    let built = world.built_with(&[edit_at(
        "cross",
        "node/1",
        (cross.x, cross.y),
        Override::Replaced {
            model: shack.to_owned(),
        },
    )]);
    // it reaches 5.4 m to the west of its zero
    let grid = KeepGrid::new(MAP, &built.kept);
    let kept = |at| grid.blocked_at(at, |kind| (kind == KeepKind::Cross).then_some(3.0));
    assert!(kept((cross.x - 7.0, cross.y)));
    assert!(!kept((cross.x - 9.0, cross.y)));
}

#[test]
fn a_wayside_cross_takes_a_narrow_place_where_there_is_no_wide_one() {
    // two wide roads with 1.4 m between them: no place is 1.5 m off both, but the plinth has room
    let south = [(200.0, 480.0), (800.0, 480.0)];
    let north = [(200.0, 520.0), (800.0, 520.0)];
    let mut world = World::new();
    world.way(KeepKind::Road, &south, 19.3);
    world.way(KeepKind::Road, &north, 19.3);
    world.simple(1, (500.0, 499.0), &[("historic", "wayside_cross")]);
    let built = world.built();
    let crosses = crosses_of(&built);
    assert_eq!(crosses.len(), 1, "{:?}", built.report);
    for corner in corners(crosses[0]) {
        assert!(off_the_way(corner, &south, 19.3) > 0.0);
        assert!(off_the_way(corner, &north, 19.3) > 0.0);
    }
}
