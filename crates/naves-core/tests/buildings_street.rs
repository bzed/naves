// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The houses of a street side on the ground (design 6.7, step 2, and 6.8): the place the row finds for them, the other
//! places and the other models that the ground leaves, and the ten metres in front of a landmark's main door.
//!
//! Positions are metres east and north of the south-west corner of the map. The map is 1:1, where a map metre is a real
//! metre, so the figures of the design can be read here directly.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::buildings::{
    Build, BuildingModel, Built, Category, Entrance, EntranceKind, Front, Ground, GroupItem,
    HouseWish, Item, MOVE_MAX_LANDMARK_M, MOVE_MAX_M, ModelSet, NoPlace, Part, Placed, REACH_M,
    RowHouse, Shape, SideHouse, Space, Style, check, footprint, fronts, landmark_fronts,
    place_group, place_side, row, zero_at,
};
use naves_core::features::{Feature, Source, classify};
use naves_core::flat::{Point, Rect, overlap_area, push};
use naves_core::heightmap::Heightmap;
use naves_core::roadnet::{RoadGraph, Stretch, build_graph};
use naves_core::surround::{BuiltLine, Followers, KeepKind, LineKind, Outline, Surroundings};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{SIDE_M, kept};

/// A terrain 100 m above the sea, which takes the ground below `SEA_M` from the houses.
fn terrain(size_m: f32, cell: f32, height: impl Fn(f64, f64) -> f64) -> Heightmap {
    buildings::terrain(size_m, cell, |x, y| 100.0 + height(x, y))
}

const MAP_M: f64 = 256.0;
const CELL_M: f32 = 4.0;
const EAST: Point = (1.0, 0.0);
const NORTH: Point = (0.0, 1.0);
const SOUTH: Point = (0.0, -1.0);
/// The line of the streets of these tests, and the way from it to its north side.
const STREET_Y: f64 = 50.0;
/// How far from the edge of the road the real walls of these houses stand, in real metres.
const AWAY_M: f64 = 2.0;

/// A house of `long` x `short` metres with a foundation `depth` deep and a door in the middle of its south side.
fn shape(long: f64, short: f64, depth: f64) -> Shape {
    let (a, b) = (long / 2.0, short / 2.0);
    Shape {
        rect: Rect {
            centre: (0.0, 0.0),
            along: EAST,
            half: (a, b),
        },
        outline: vec![(-a, -b), (a, -b), (a, b), (-a, b)],
        height: 6.0,
        depth,
        floor: Some(0.6),
        entrances: vec![Entrance {
            at: (0.0, -b),
            dir: SOUTH,
            width: 1.2,
            sill: 0.1,
            stairs: false,
            kind: EntranceKind::Door,
        }],
        enterable: true,
    }
}

/// A house of `long` x `short` metres with a foundation `depth` deep and no door: what is looked at there is the
/// foundation alone.
fn shape_without_doors(long: f64, short: f64, depth: f64) -> Shape {
    Shape {
        entrances: Vec::new(),
        ..shape(long, short, depth)
    }
}

/// A model of the catalogue as a house.
fn model(path: &str, long: f64, short: f64, depth: f64) -> BuildingModel {
    BuildingModel {
        path: path.to_string(),
        shape: shape(long, short, depth),
        category: Category::House,
        style: Style::Any,
        weight: 1.0,
        storeys: 1,
        palace: None,
        set: None,
        places: Vec::new(),
        climate: None,
        purpose: None,
        usage: Vec::new(),
        loot: false,
        archive: "a.pbo".to_string(),
    }
}

/// The real building of a model as OpenStreetMap draws it beside a road that runs east.
fn wall(model: &BuildingModel) -> Rect {
    Rect {
        centre: (0.0, STREET_Y),
        along: EAST,
        half: model.shape.rect.half,
    }
}

/// A house that wants a place beside the street: its model, its foot point, the real distance to the road and its worth.
fn house(model: &BuildingModel, along_m: f64, worth: f64) -> SideHouse<'_> {
    SideHouse {
        house: HouseWish {
            along_m,
            away_m: AWAY_M,
            wall: wall(model),
            worth,
            row_house: false,
        },
        model,
        look: None,
        max_move_m: MOVE_MAX_M,
    }
}

/// A house that is made to stand wall to wall.
fn row_house(model: &BuildingModel, along_m: f64, worth: f64) -> SideHouse<'_> {
    SideHouse {
        house: HouseWish {
            row_house: true,
            ..house(model, along_m, worth).house
        },
        ..house(model, along_m, worth)
    }
}

/// What the row alone makes of a house.
fn as_row<'a>(one: &SideHouse<'a>) -> RowHouse<'a> {
    RowHouse {
        shape: &one.model.shape,
        along_m: one.house.along_m,
        away_m: one.house.away_m,
        wall: one.house.wall,
        worth: one.house.worth,
        row_house: one.house.row_house,
    }
}

/// A street of the road graph and of the surroundings, with what was built of it.
struct Bed {
    features: Vec<Feature>,
    around: Surroundings,
    graph: RoadGraph,
}

impl Bed {
    fn new() -> Self {
        Bed {
            features: Vec::new(),
            around: Surroundings::default(),
            graph: RoadGraph {
                stretches: Vec::new(),
                crossings: Vec::new(),
            },
        }
    }

    /// A street of one way, drawn as `drawn`, of which `built` was built.
    fn street(&mut self, way: i64, drawn: &[Point], built: &[Point]) -> &mut Self {
        self.street_pieces(way, drawn, &[built.to_vec()])
    }

    /// A street of one way, drawn as `drawn`, of which the `runs` were built: a street built in pieces has a hole in
    /// the front between them.
    fn street_pieces(&mut self, way: i64, drawn: &[Point], runs: &[Vec<Point>]) -> &mut Self {
        let nodes: Vec<i64> = (0..drawn.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap_or(0))
            .collect();
        let tags = BTreeMap::from([("highway".to_string(), "residential".to_string())]);
        self.features.push(Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: Source::Osm,
            kind: classify(&tags).expect("a road"),
            points: drawn.to_vec(),
            nodes,
        });
        self.graph = build_graph(&self.features);
        for run in runs {
            self.around.kept.push(kept(
                KeepKind::Road,
                Outline::Strip {
                    line: run.clone(),
                    half_m: 3.5,
                },
            ));
        }
        self.around.lines.push(BuiltLine {
            id: format!("osm/way/{way}"),
            kind: LineKind::Road,
            original: drawn.to_vec(),
            built: runs.to_vec(),
            half_width_m: 3.5,
            unpaved: false,
            main: false,
        });
        self
    }

    /// The line of the street as it was built.
    fn built(&self) -> &[Point] {
        self.around
            .lines
            .first()
            .and_then(|line| line.built.first())
            .map(Vec::as_slice)
            .expect("a built street")
    }

    fn followers(&self) -> Followers {
        Followers::new(&self.around)
    }

    fn space(&self) -> Space {
        Space::new(&self.around, MAP_M)
    }

    fn stretch(&self, way: i64) -> &Stretch {
        self.graph
            .stretches
            .iter()
            .find(|s| s.made_of().contains(&way))
            .expect("a stretch of the way")
    }

    /// The north side of the street of way `way`.
    fn side(&self, way: i64) -> naves_core::buildings::SideId {
        naves_core::buildings::SideId {
            stretch: self.stretch(way).id.clone(),
            left: true,
        }
    }

    fn front(&self, way: i64, space: &Space) -> Option<Front> {
        naves_core::buildings::front(&self.side(way), self.stretch(way), &self.followers(), space)
    }
}

/// A straight street from the west edge to `to` metres east, on the line of these tests: a place along it is the x of the
/// map, which makes the figures of the design readable here.
fn straight(to: f64) -> Bed {
    let mut bed = Bed::new();
    bed.street(
        1,
        &[(0.0, STREET_Y), (to, STREET_Y)],
        &[(0.0, STREET_Y), (to, STREET_Y)],
    );
    bed
}

/// The ground of the map as it is: every vertex free.
fn free(hm: &Heightmap) -> Vec<bool> {
    vec![false; hm.h.len()]
}

/// The vertices the ground holds, by `hold`, in the order of [`Heightmap::h`].
fn held(hm: &Heightmap, hold: impl Fn(f64, f64) -> bool) -> Vec<bool> {
    let cell = f64::from(hm.cell_m);
    let mut out = Vec::with_capacity(hm.h.len());
    for row in 0..hm.size {
        for col in 0..hm.size {
            out.push(hold(f64::from(col) * cell, f64::from(row) * cell));
        }
    }
    // a map without a vertex at the far edge is short of a row: the flags of the rest are free
    out.resize(hm.h.len(), false);
    out
}

/// The middle and the turn of a house that stands.
fn stood(build: &Build<'_>) -> Option<(Point, f64)> {
    match build {
        Build::Stands { centre, yaw, .. } => Some((*centre, *yaw)),
        Build::Dropped(_) => None,
    }
}

/// Whether the ground was shaped for a house that stands.
fn shaped(build: &Build<'_>) -> bool {
    match build {
        Build::Stands { seat, .. } => seat.shaped,
        Build::Dropped(_) => panic!("the house does not stand"),
    }
}

/// The path of the model of a house that stands.
fn model_of<'a>(build: &'a Build<'a>) -> Option<&'a str> {
    match build {
        Build::Stands {
            standing: Built::Model(model),
            ..
        } => Some(model.path.as_str()),
        Build::Stands {
            standing: Built::Palace(_),
            ..
        }
        | Build::Dropped(_) => None,
    }
}

/// Why a house does not stand.
fn dropped(build: &Build<'_>) -> NoPlace {
    match build {
        Build::Stands { .. } => panic!("the house stands"),
        Build::Dropped(why) => *why,
    }
}

/// The gap between two rectangles in map metres: 0 when they touch or one holds the other.
fn gap_m(a: &Rect, b: &Rect) -> f64 {
    if push(a, b, 0.0).is_some() {
        return 0.0;
    }
    let mut least = f64::INFINITY;
    for corner in a.corners() {
        least = least.min(b.distance(corner));
    }
    for corner in b.corners() {
        least = least.min(a.distance(corner));
    }
    least
}

/// The point `at_m` along the polyline `line`, in map metres from its start.
fn along_point(line: &[Point], at_m: f64) -> Point {
    let mut run = 0.0;
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if run + length >= at_m {
            let share = if length > 0.0 {
                (at_m - run) / length
            } else {
                0.0
            };
            return (a.0 + share * (b.0 - a.0), a.1 + share * (b.1 - a.1));
        }
        run += length;
    }
    *line.last().expect("a point of the line")
}

/// The unit direction of the polyline `line` at the place `at_m`.
fn along_dir(line: &[Point], at_m: f64) -> Point {
    let mut run = 0.0;
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if run + length >= at_m && length > 0.0 {
            return ((b.0 - a.0) / length, (b.1 - a.1) / length);
        }
        run += length;
    }
    EAST
}

/// The place of `p` along the polyline `line`, in map metres from its start.
fn along_of(line: &[Point], p: Point) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    let mut run = 0.0;
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let way = (b.0 - a.0, b.1 - a.1);
        let square = way.0 * way.0 + way.1 * way.1;
        let length = square.sqrt();
        let share = if square > 0.0 {
            (((p.0 - a.0) * way.0 + (p.1 - a.1) * way.1) / square).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let on = (a.0 + share * way.0, a.1 + share * way.1);
        let apart = (p.0 - on.0).hypot(p.1 - on.1);
        if apart < best.0 {
            best = (apart, run + share * length);
        }
        run += length;
    }
    best.1
}

/// Whether `p` is on the left of the polyline `line` in the direction it is drawn, by its nearest segment.
fn on_the_left(line: &[Point], p: Point) -> bool {
    let mut best = (f64::INFINITY, 0.0);
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let way = (b.0 - a.0, b.1 - a.1);
        let square = way.0 * way.0 + way.1 * way.1;
        let share = if square > 0.0 {
            (((p.0 - a.0) * way.0 + (p.1 - a.1) * way.1) / square).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let on = (a.0 + share * way.0, a.1 + share * way.1);
        let apart = (p.0 - on.0).hypot(p.1 - on.1);
        if apart < best.0 {
            best = (apart, way.0 * (p.1 - a.1) - way.1 * (p.0 - a.0));
        }
    }
    best.1 > 0.0
}

/// The houses in a shuffled order, by a fixed seed.
fn shuffled<'a>(houses: &[SideHouse<'a>], seed: u64) -> Vec<SideHouse<'a>> {
    let mut out = houses.to_vec();
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    let mut at = out.len();
    while at > 1 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let pick = usize::try_from(state >> 33).unwrap_or(0) % at;
        at -= 1;
        out.swap(at, pick);
    }
    out
}

// ---------------------------------------------------------------- the houses of a side on the ground

/// A house with a door in the middle of its south side and one in the middle of its west side.
fn shape_two_doors(long: f64, short: f64, depth: f64) -> Shape {
    let mut one = shape(long, short, depth);
    one.entrances.push(Entrance {
        at: (-long / 2.0, 0.0),
        dir: (-1.0, 0.0),
        width: 1.2,
        sill: 0.1,
        stairs: false,
        kind: EntranceKind::Door,
    });
    one
}

#[test]
fn a_side_door_may_not_open_into_the_house_beside_it() {
    // a row house stands with its west wall at 110 m, and another one wants to stand 1 m east of it: two row houses may
    // touch, but the door in the west wall of the second needs the two metres before it, which is the first one's ground
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [BuildingModel {
        shape: shape_two_doors(10.0, 8.0, 1.8),
        ..model("a.p3d", 10.0, 8.0, 1.8)
    }];
    let set = ModelSet::new(&models);
    let standing = footprint(
        &models[0].shape,
        (105.0, STREET_Y + 3.5 + AWAY_M + 4.0),
        0.0,
    );
    space.take(standing, &[], true);
    let houses = [row_house(&models[0], 116.0, 100.0)];
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    let (centre, yaw) = stood(&built[0]).unwrap_or_else(|| panic!("lost: {:?}", built[0]));
    let placed = footprint(&models[0].shape, centre, yaw);
    let doors = fronts(&models[0].shape, centre, yaw);
    for door in &doors {
        assert!(
            push(door, &standing, 0.0).is_none(),
            "a door keeps its ground free of the house at 110 m: {door:?} meets {standing:?}, the house stands at \
             {:?}",
            placed.centre
        );
    }
}

#[test]
fn a_house_on_good_ground_stands_where_the_row_puts_it() {
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [
        house(&models[0], 60.0, 80.0),
        house(&models[0], 100.0, 60.0),
    ];
    let as_row_houses: Vec<RowHouse<'_>> = houses.iter().map(as_row).collect();
    let by_row = row(&as_row_houses, &front, &space);
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    for (i, build) in built.iter().enumerate() {
        let (centre, _) = stood(build).unwrap_or_else(|| panic!("{i} lost: {build:?}"));
        let stand = by_row[i]
            .as_ref()
            .unwrap_or_else(|why| panic!("the row finds no place for {i}: {why:?}"));
        assert!(
            (centre.0 - stand.centre.0).abs() < 1e-6 && (centre.1 - stand.centre.1).abs() < 1e-6,
            "the house stands where the row puts it: {centre:?} against {:?}",
            stand.centre
        );
        assert_eq!(model_of(build), Some("a.p3d"));
        assert!(!shaped(build), "flat ground is left as it is");
    }
}

#[test]
fn a_steep_spot_sends_it_along_the_street() {
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [house(&models[0], 42.0, 80.0)];
    // a cliff of 20 m between 36 and 44 m east: no house stands across it
    let hm = terrain(SIDE_M, CELL_M, |x, _| {
        if (36.0..44.0).contains(&x) { 20.0 } else { 0.0 }
    });
    let mut ground = Ground::new(&hm, &free(&hm));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    let (centre, _) = stood(&built[0]).unwrap_or_else(|| panic!("lost: {:?}", built[0]));
    let moved_m = centre.0 - 42.0;
    assert!(
        moved_m > 1.0,
        "the house leaves the steep spot: {moved_m} m"
    );
    assert!(
        moved_m <= 12.0,
        "and takes the nearest ground beyond the cliff: {moved_m} m"
    );
}

#[test]
fn nothing_within_60_m_drops_it_with_the_ground_as_the_reason() {
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [house(&models[0], 60.0, 80.0)];
    // a stair of 20 m steps every 6 m: no house of these stands anywhere near
    let hm = terrain(SIDE_M, CELL_M, |x, _| 20.0 * (x / 6.0).floor());
    let mut ground = Ground::new(&hm, &free(&hm));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    assert_eq!(
        dropped(&built[0]),
        NoPlace::Ground,
        "the ground is the reason, not the room: {:?}",
        built[0]
    );
}

#[test]
fn a_house_crosses_a_slope_55_m_wide_and_not_one_70_m_wide() {
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [house(&models[0], 42.0, 80.0)];
    // a stair of 20 m every 6 m takes no house of this size, and a flat window in it takes one: 55 m from the foot of
    // the house is found and 70 m is not, both beyond the 20 m that were tried before
    for (from, to, stands) in [(96.0, 120.0, true), (110.0, 130.0, false)] {
        let bed = straight(190.0);
        let mut space = bed.space();
        let front = bed.front(1, &space).expect("a front of the street");
        let hm = terrain(SIDE_M, CELL_M, |x, _| {
            if (from..to).contains(&x) {
                0.0
            } else {
                20.0 * (x / 6.0).floor()
            }
        });
        let mut ground = Ground::new(&hm, &free(&hm));
        let built = place_side(&houses, &front, &mut space, &mut ground, &set);
        if stands {
            let (centre, _) = stood(&built[0])
                .unwrap_or_else(|| panic!("no place in {from}..{to}: {:?}", built[0]));
            assert!(
                centre.0 > from && centre.0 < to,
                "the house stands in the window {from}..{to}: {}",
                centre.0
            );
        } else {
            assert_eq!(
                dropped(&built[0]),
                NoPlace::Ground,
                "nothing in {from}..{to} is within 60 m: {:?}",
                built[0]
            );
        }
    }
}

#[test]
fn a_second_house_of_the_same_model_asks_the_ground_with_its_own_limit() {
    // the row has no part of this front, so both houses search the same places along it, and they agree in all but the
    // earth they may move: the first finds no ground it may take, and the second must be asked about its own limit
    // instead of being served the answers the first had
    let mut bed = straight(14.0);
    bed.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Ring {
            outer: vec![(0.0, 62.0), (14.0, 62.0), (14.0, 66.0), (0.0, 66.0)],
            holes: Vec::new(),
        },
    ));
    let models = [model("a.p3d", 10.0, 4.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [
        SideHouse {
            max_move_m: 0.2,
            ..house(&models[0], 6.0, 80.0)
        },
        house(&models[0], 6.0, 80.0),
    ];
    // a stair of 2.5 m every 6 m: no pad of this size stands as it is, and some of them stand within the 2.5 m of the
    // second
    let hm = terrain(SIDE_M, CELL_M, |x, _| 2.5 * (x / 6.0).floor());
    let mut ground = Ground::new(&hm, &free(&hm));
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    assert_eq!(
        dropped(&built[0]),
        NoPlace::Ground,
        "the first may move no earth: {built:?}"
    );
    // with the answers of the first kept, the second would be dropped with the same places asked of the ground
    assert!(
        stood(&built[1]).is_some(),
        "the second is asked for itself: {built:?}"
    );
}

#[test]
fn two_houses_that_agree_but_for_their_distance_keep_their_order() {
    // the row has no part of this front — a lot keeps the eight metres a probe needs — so only the places along the front
    // are left, and they hold one of these houses. The two agree in worth, foot, model and wall and differ only in the
    // distance to the road they were drawn with: which one stands must follow from the houses themselves, not from the
    // order the input comes in
    let mut bed = straight(14.0);
    bed.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Ring {
            outer: vec![(0.0, 62.0), (14.0, 62.0), (14.0, 66.0), (0.0, 66.0)],
            holes: Vec::new(),
        },
    ));
    let models = [model("a.p3d", 10.0, 4.0, 1.8)];
    let set = ModelSet::new(&models);
    let near = house(&models[0], 6.0, 80.0);
    let far = SideHouse {
        house: HouseWish {
            away_m: 2.4,
            ..near.house
        },
        ..near
    };
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut places = Vec::new();
    for houses in [[near, far], [far, near]] {
        let mut space = bed.space();
        let front = bed.front(1, &space).expect("a front of the street");
        let mut ground = Ground::new(&flat, &free(&flat));
        let built = place_side(&houses, &front, &mut space, &mut ground, &set);
        let standing: Vec<(Point, f64)> = built.iter().filter_map(stood).collect();
        assert_eq!(
            standing.len(),
            1,
            "one of the two stands: {standing:?} of {built:?}"
        );
        let (at, turn) = standing.first().copied().expect("the one that stands");
        places.push((at.0.to_bits(), at.1.to_bits(), turn.to_bits()));
    }
    assert_eq!(
        places.first(),
        places.last(),
        "the same house stands for both orders of the input"
    );
}

#[test]
fn a_deeper_foundation_comes_first_on_a_slope() {
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    // the model the house was chosen as, and two that may stand in for it: the bigger of the two is the shallower, and
    // the smaller one's foundation reaches as deep as that of the house itself
    let models = [
        model("a.p3d", 10.0, 8.0, 1.8),
        model("shallow.p3d", 9.0, 7.0, 1.7),
        model("deep.p3d", 8.0, 6.0, 1.9),
    ];
    let mut models = models;
    for model in &mut models {
        model.shape = shape_without_doors(
            2.0 * model.shape.rect.half.0,
            2.0 * model.shape.rect.half.1,
            model.shape.depth,
        );
    }
    let set = ModelSet::new(&models);
    let houses = [house(&models[0], 42.0, 80.0)];
    // a slope of 25 % across the depth of the houses, which the ground holds: the model the house was chosen as needs
    // more of a foundation than it has, and both others stand where the row put the house
    let hm = terrain(SIDE_M, CELL_M, |_, y| 0.25 * y);
    let mut ground = Ground::new(&hm, &held(&hm, |_, _| true));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    let (centre, _) = stood(&built[0]).unwrap_or_else(|| panic!("lost: {:?}", built[0]));
    assert_eq!(
        model_of(&built[0]),
        Some("deep.p3d"),
        "the deep foundation comes first: {:?}",
        built[0]
    );
    assert!(
        (centre.0 - 42.0).abs() < 1.5,
        "and it stands where the row put the house: {}",
        centre.0
    );
}

#[test]
fn a_smaller_model_fits_before_the_river() {
    let mut bed = straight(190.0);
    bed.around.kept.push(kept(
        KeepKind::WaterBank,
        Outline::Strip {
            line: vec![(0.0, 66.0), (190.0, 66.0)],
            half_m: 1.5,
        },
    ));
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [
        model("a.p3d", 10.0, 8.0, 1.8),
        model("small.p3d", 8.0, 5.0, 1.8),
    ];
    let set = ModelSet::new(&models);
    let houses = [house(&models[0], 60.0, 80.0)];
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    let (centre, _) = stood(&built[0]).unwrap_or_else(|| panic!("lost: {:?}", built[0]));
    assert_eq!(
        model_of(&built[0]),
        Some("small.p3d"),
        "the smaller model fits before the water: {:?}",
        built[0]
    );
    assert!(
        (centre.0 - 60.0).abs() < 2.0,
        "and it stands where the house wants to: {}",
        centre.0
    );
    // with nothing smaller to stand in, the house has no room between the road and the water
    let only = [model("a.p3d", 10.0, 8.0, 1.8)];
    let alone = ModelSet::new(&only);
    let mut space = bed.space();
    let mut ground = Ground::new(&flat, &free(&flat));
    let houses = [house(&only[0], 60.0, 80.0)];
    let built = place_side(&houses, &front, &mut space, &mut ground, &alone);
    assert_eq!(dropped(&built[0]), NoPlace::Room);
}

#[test]
fn a_full_part_still_takes_a_small_house_in_the_gap() {
    // a lot 1 m from the back of a house of 8 m cuts the front where an 8 m deep probe does not fit; a house of 5 m
    // deep does, and there the smaller model stands although the part of the row is full
    let mut bed = straight(50.0);
    bed.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Ring {
            outer: vec![(40.0, 62.0), (58.0, 62.0), (58.0, 65.0), (40.0, 65.0)],
            holes: Vec::new(),
        },
    ));
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [
        model("big.p3d", 12.0, 8.0, 1.8),
        model("a.p3d", 10.0, 8.0, 1.8),
        model("small.p3d", 8.0, 5.0, 1.8),
    ];
    let set = ModelSet::new(&models);
    let houses = [
        house(&models[0], 15.0, 100.0),
        house(&models[0], 29.0, 90.0),
        house(&models[1], 35.0, 10.0),
    ];
    let as_row_houses: Vec<RowHouse<'_>> = houses.iter().map(as_row).collect();
    let by_row = row(&as_row_houses, &front, &space);
    assert!(
        by_row[2].is_err(),
        "the part of the row is full for the third house: {:?}",
        by_row[2]
    );
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    let (centre, _) = stood(&built[2]).unwrap_or_else(|| panic!("lost: {:?}", built[2]));
    assert_eq!(
        model_of(&built[2]),
        Some("small.p3d"),
        "the smaller model fits in the gap: {:?}",
        built[2]
    );
    assert!(
        centre.0 > 40.0,
        "in the gap the row has no part for: {}",
        centre.0
    );
    // with nothing smaller to stand in, the third house fits nowhere beside the street
    let alone = ModelSet::new(&models[..2]);
    let mut space = bed.space();
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_side(&houses, &front, &mut space, &mut ground, &alone);
    assert_eq!(dropped(&built[2]), NoPlace::Room);
}

#[test]
fn no_house_stands_in_a_hole_of_the_front() {
    // the street was built in two pieces 40 m apart: nothing stands where nothing was built
    let mut bed = Bed::new();
    bed.street_pieces(
        1,
        &[(0.0, STREET_Y), (150.0, STREET_Y)],
        &[
            vec![(0.0, STREET_Y), (30.0, STREET_Y)],
            vec![(50.0, STREET_Y), (150.0, STREET_Y)],
        ],
    );
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [house(&models[0], 30.0, 80.0)];
    // the pieces lie on a slope that the ground holds, and the hole between them is flat: a house that the row put
    // refused would stand there if the places were taken from the planned line alone
    let hm = terrain(SIDE_M, CELL_M, |x, y| {
        if (30.0..48.0).contains(&x) {
            0.0
        } else {
            0.3 * y
        }
    });
    let mut ground = Ground::new(&hm, &held(&hm, |_, _| true));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    assert_eq!(
        dropped(&built[0]),
        NoPlace::Ground,
        "the house goes rather than into the hole: {:?}",
        built[0]
    );
}

#[test]
fn row_houses_still_touch() {
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [model("a.p3d", 8.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses = [
        row_house(&models[0], 40.0, 80.0),
        row_house(&models[0], 48.0, 80.0),
    ];
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    let (a, _) = stood(&built[0]).unwrap_or_else(|| panic!("lost: {:?}", built[0]));
    let (b, _) = stood(&built[1]).unwrap_or_else(|| panic!("lost: {:?}", built[1]));
    let rect = |centre: Point| footprint(&models[0].shape, centre, 0.0);
    let gap = gap_m(&rect(a), &rect(b));
    assert!(gap < 0.05, "row houses stand wall to wall: {gap} m");
}

/// Three row houses wall to wall on streets of many directions: the last digits of the numbers do not part them.
#[test]
fn row_houses_touch_beside_a_street_of_any_direction() {
    let models = [model("a.p3d", 8.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    for step in 0..60_u32 {
        let turn = 0.013 + f64::from(step) * std::f64::consts::TAU / 60.0;
        let at = |away: f64| (128.0 + away * turn.cos(), 128.0 + away * turn.sin());
        let line = [at(-100.0), at(100.0)];
        let mut bed = Bed::new();
        bed.street(1, &line, &line);
        let mut space = bed.space();
        let front = bed.front(1, &space).expect("a front of the street");
        let mut ground = Ground::new(&flat, &free(&flat));
        let houses = [
            row_house(&models[0], 92.0, 80.0),
            row_house(&models[0], 100.0, 80.0),
            row_house(&models[0], 108.0, 80.0),
        ];
        let built = place_side(&houses, &front, &mut space, &mut ground, &set);
        let mut at_m: Vec<f64> = built
            .iter()
            .filter_map(|one| stood(one).map(|(centre, _)| along_of(&line, centre)))
            .collect();
        at_m.sort_by(f64::total_cmp);
        assert_eq!(at_m.len(), 3, "one is lost at {turn}: {built:?}");
        for pair in at_m.windows(2) {
            assert!(
                (pair[1] - pair[0] - 8.0).abs() < 0.05,
                "they do not stand wall to wall at {turn}: {at_m:?}"
            );
        }
    }
}

// ---------------------------------------------------------------- points of interest

#[test]
fn the_landmark_stays_beside_the_moved_road() {
    // the street was planned along y = 50 and built along y = 60
    let mut bed = Bed::new();
    bed.street(
        1,
        &[(0.0, STREET_Y), (180.0, STREET_Y)],
        &[(0.0, 60.0), (180.0, 60.0)],
    );
    let space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    for at in [0.0, 40.0, 80.0, 120.0] {
        let moved = front.moved(at).expect("the road was moved at that foot");
        assert!(
            moved.0.abs() < 0.5 && (moved.1 - 10.0).abs() < 0.5,
            "the move at {at} m is 10 m north: {moved:?}"
        );
    }
    assert!(front.moved(f64::NAN).is_none());
    // placed where the move puts it, the landmark stands beside the road as built: its wall keeps the two metres it was
    // drawn with from the edge of that road, not from the edge of the one that was planned
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    // what the user drew: the south wall two metres from the planned road, at 55.5 m
    let site = (100.0, STREET_Y + 3.5 + 2.0 + 4.0);
    let mut space = bed.space();
    let moved = front.moved(100.0).expect("the road was moved at that foot");
    let centre = (site.0 + moved.0, site.1 + moved.1);
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let item = GroupItem {
        item: Item {
            site: 0,
            wish: footprint(&models[0].shape, centre, 0.0),
            reach_m: REACH_M,
            worth: 1e6,
            row_house: false,
            road: None,
        },
        wall: Rect {
            centre: site,
            along: EAST,
            half: models[0].shape.rect.half,
        },
        road: Some(SOUTH),
        yard: None,
        built: Built::Model(&models[0]),
        max_move_m: MOVE_MAX_LANDMARK_M,
        landmark: true,
        look: None,
        yaw: 0.0,
        behind: None,
    };
    let built = place_group(std::slice::from_ref(&item), &mut space, &mut ground, &set);
    let (at, turn) = stood(&built[0]).expect("the landmark stands");
    let rect = footprint(&models[0].shape, at, turn);
    let away = rect.centre.1 - rect.half.1 - (60.0 + 3.5);
    assert!(
        (away - 2.0).abs() < 0.5,
        "the landmark keeps its two metres from the road as built: {away} m at {at:?}"
    );
    // without the move the very same wish would stand in the road as built and be pushed off it, so the move is what
    // puts it beside its road
    let mut space = bed.space();
    let mut ground = Ground::new(&flat, &free(&flat));
    let mut item = item;
    item.item.wish = footprint(&models[0].shape, site, 0.0);
    let built = place_group(&[item], &mut space, &mut ground, &set);
    let (at, turn) = stood(&built[0]).expect("the landmark stands somewhere");
    let rect = footprint(&models[0].shape, at, turn);
    let pushed = rect.centre.1 - rect.half.1 - (60.0 + 3.5);
    assert!(
        (pushed - 2.0).abs() > 0.5,
        "without the move it does not stand its two metres from the road as built: {pushed} m at {at:?}"
    );
}

#[test]
fn ten_metres_stay_free_before_a_church() {
    // a church with two doors of one width: the one that faces the road is the main one
    let mut church = shape(16.0, 10.0, 1.8);
    church.entrances = vec![
        Entrance {
            at: (0.0, -5.0),
            dir: SOUTH,
            width: 2.0,
            sill: 0.1,
            stairs: false,
            kind: EntranceKind::Door,
        },
        Entrance {
            at: (0.0, 5.0),
            dir: NORTH,
            width: 2.0,
            sill: 0.1,
            stairs: false,
            kind: EntranceKind::Door,
        },
    ];
    let centre = (100.0, 60.0);
    let yaw = 0.0;
    let kept = landmark_fronts(&church, centre, yaw, Some(SOUTH), None);
    assert_eq!(
        kept.len(),
        2,
        "both doors keep ground free in front of them"
    );
    let road = kept
        .iter()
        .min_by(|a, b| a.centre.1.total_cmp(&b.centre.1))
        .copied()
        .expect("the ground before the door towards the road");
    assert!(
        (2.0 * road.half.0 - 10.0).abs() < 1e-9,
        "ten metres stay free before the main door: {} m",
        2.0 * road.half.0
    );
    let away = kept
        .iter()
        .max_by(|a, b| a.centre.1.total_cmp(&b.centre.1))
        .copied()
        .expect("the ground before the door away from the road");
    assert!(
        (2.0 * away.half.0 - 2.0).abs() < 1e-9,
        "and two before the other one: {} m",
        2.0 * away.half.0
    );
    // an ordinary house keeps two metres in front of every door
    let ordinary = shape(10.0, 8.0, 1.8);
    for front in fronts(&ordinary, centre, yaw) {
        assert!(
            (2.0 * front.half.0 - 2.0).abs() < 1e-9,
            "an ordinary house keeps two metres: {} m",
            2.0 * front.half.0
        );
    }
}

#[test]
fn a_house_goes_elsewhere_when_a_church_keeps_ten_metres_before_its_door() {
    // a church beside the street, its door to the road, and a shallow house of the side whose middle lies in front of
    // that door: with the ten metres of a landmark the house finds no room there, with the two of an ordinary house it
    // stands where it wants to
    let models = [
        model("church.p3d", 16.0, 10.0, 1.8),
        model("house.p3d", 10.0, 4.0, 1.8),
    ];
    let set = ModelSet::new(&models);
    // the church stands 22 m north of the line of the street, its south wall at 67 m: ten metres before it reach down
    // to 57 m, and the house of 4 m depth at its two metres from the road covers 55.5 to 59.5 m
    let site = (100.0, STREET_Y + 22.0);
    for landmark in [true, false] {
        let bed = straight(190.0);
        let mut space = bed.space();
        let front = bed.front(1, &space).expect("a front of the street");
        let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
        let mut ground = Ground::new(&flat, &free(&flat));
        let item = GroupItem {
            item: Item {
                site: 0,
                wish: footprint(&models[0].shape, site, 0.0),
                reach_m: REACH_M,
                worth: 1e6,
                row_house: false,
                road: None,
            },
            wall: Rect {
                centre: site,
                along: EAST,
                half: models[0].shape.rect.half,
            },
            road: Some(SOUTH),
            yard: None,
            built: Built::Model(&models[0]),
            look: None,
            max_move_m: MOVE_MAX_LANDMARK_M,
            landmark,
            yaw: 0.0,
            behind: None,
        };
        let church = place_group(&[item], &mut space, &mut ground, &set);
        assert!(
            matches!(church[0], Build::Stands { .. }),
            "the church stands (landmark {landmark}): {:?}",
            church[0]
        );
        let houses = [house(&models[1], 100.0, 80.0)];
        let built = place_side(&houses, &front, &mut space, &mut ground, &set);
        let (at, _) = stood(&built[0]).unwrap_or_else(|| panic!("lost: {:?}", built[0]));
        if landmark {
            assert!(
                (at.0 - 100.0).abs() > 1.0,
                "ten metres before the door are taken, so the house goes elsewhere: {at:?}"
            );
        } else {
            assert!(
                (at.0 - 100.0).abs() < 1.0,
                "two metres only, so the house stands in front of the door: {at:?}"
            );
        }
    }
}

#[test]
fn a_palace_stands_beside_a_street() {
    let bed = straight(190.0);
    let mut space = bed.space();
    let models = [
        model("left.p3d", 8.0, 8.0, 1.8),
        model("right.p3d", 8.0, 8.0, 1.8),
    ];
    let set = ModelSet::new(&models);
    let parts = vec![
        Part {
            model: &models[0],
            along: -4.0,
            across: 0.0,
            yaw: 0.0,
        },
        Part {
            model: &models[1],
            along: 4.0,
            across: 0.0,
            yaw: 0.0,
        },
    ];
    let palace = naves_core::buildings::palace_shape(&parts).expect("a palace of two parts");
    let centre = (100.0, 60.0);
    let yaw = 0.0;
    let house = GroupItem {
        item: Item {
            site: 0,
            wish: footprint(&palace, centre, yaw),
            reach_m: REACH_M,
            worth: 1e6,
            row_house: false,
            road: None,
        },
        wall: Rect {
            centre,
            along: EAST,
            half: palace.rect.half,
        },
        road: Some(SOUTH),
        yard: None,
        built: Built::Palace(parts.clone()),
        max_move_m: naves_core::buildings::MOVE_MAX_LANDMARK_M,
        landmark: true,
        look: None,
        yaw,
        behind: None,
    };
    let flat = terrain(SIDE_M, CELL_M, |_, _| 0.0);
    let mut ground = Ground::new(&flat, &free(&flat));
    let built = place_group(&[house], &mut space, &mut ground, &set);
    assert!(
        matches!(built[0], Build::Stands { .. }),
        "the palace stands beside the street: {:?}",
        built[0]
    );
    let (at, turn) = stood(&built[0]).expect("it stands");
    // the wall of a house keeps two metres from the edge of the road
    let places = naves_core::buildings::palace_places(&parts, at, turn);
    for (part, (zero, yaw)) in parts.iter().zip(places) {
        let shape = &part.model.shape;
        let middle = naves_core::buildings::centre_at(shape, zero, yaw);
        let rect = footprint(shape, middle, yaw);
        assert!(
            rect.centre.1 - rect.half.1 >= STREET_Y + 3.5 + 2.0 - 0.3,
            "a part of the palace keeps its distance to the road: {rect:?}"
        );
    }
}

// ---------------------------------------------------------------- over bent streets and random ground

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 16,
        rng_seed: RngSeed::Fixed(20_270_102),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/buildings-street.txt",
        ))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn houses_of_a_bent_street_keep_their_side_and_the_ground(
        bends in prop::collection::vec(-0.4_f64..0.4, 2..=4),
        wishes in prop::collection::vec(10.0_f64..120.0, 1..=4),
        slope in -0.1_f64..0.1,
        walls in prop::collection::vec((0.0_f64..10.0, 0.0_f64..100.0), 0..=2),
    ) {
        // a street that bends, 20 m a piece
        let mut drawn = vec![(100.0, 120.0)];
        let mut heading = 0.0_f64;
        for &bend in &bends {
            heading += bend;
            let last = *drawn.last().expect("a point");
            drawn.push((last.0 + 20.0 * heading.cos(), last.1 + 20.0 * heading.sin()));
        }
        let mut bed = Bed::new();
        bed.street(1, &drawn, &drawn);
        let mut space = bed.space();
        for &(away, at) in &walls {
            let p = along_point(&drawn, at.min(60.0));
            // a wall of a house of someone else, 6 m across, 2 m from the line's north side
            space.take(
                Rect {
                    centre: (p.0, p.1 + 3.5 + away),
                    along: EAST,
                    half: (6.0, 3.0),
                },
                &[],
                false,
            );
        }
        let Some(front) = bed.front(1, &space) else {
            return Ok(());
        };
        let models = [
            model("a.p3d", 8.0, 6.0, 1.8),
            model("small.p3d", 7.0, 5.0, 1.8),
        ];
        let set = ModelSet::new(&models);
        // a worth of its own for each, so that the order of the work is the order of the houses
        let houses: Vec<SideHouse<'_>> = wishes
            .iter()
            .enumerate()
            .map(|(i, &along_m)| SideHouse {
                house: HouseWish {
                    along_m,
                    away_m: AWAY_M,
                    wall: Rect {
                        centre: along_point(&drawn, along_m),
                        along: along_dir(&drawn, along_m),
                        half: (4.0, 3.0),
                    },
                    worth: 100.0 - num(i),
                    row_house: false,
                },
                model: &models[0],
                look: None,
                max_move_m: MOVE_MAX_M,
            })
            .collect();
        let hm = terrain(SIDE_M, CELL_M, |x, y| slope * (x + y) / 2.0);
        let before = space.clone();
        let ground_before = Ground::new(&hm, &free(&hm));
        let mut ground = ground_before.clone();
        let built = place_side(&houses, &front, &mut space, &mut ground, &set);
        let mut placed: Vec<Held<'_>> = Vec::new();
        for (i, build) in built.iter().enumerate() {
            let Build::Stands {
                standing: Built::Model(model),
                centre,
                yaw,
                seat,
            } = build
            else {
                continue;
            };
            let one = &houses[i];
            let rect = footprint(&model.shape, *centre, *yaw);
            // each on the side of the street it belongs to
            prop_assert!(
                on_the_left(&drawn, *centre),
                "the house {} stands on its side: {:?}",
                i,
                centre
            );
            // each within 60 m along the street of its foot
            let wish = one.house.along_m;
            let foot = front.foot(wish).unwrap_or(f64::NAN);
            let at = along_of(bed.built(), *centre);
            // the reach is measured along the front, `at` along the middle of the road: beside a bend the two differ by
            // the turn times the distance between them
            let turn: f64 = bends.iter().map(|bend| bend.abs()).sum();
            let on = along_point(bed.built(), at);
            let bend_m = turn * (centre.0 - on.0).hypot(centre.1 - on.1);
            prop_assert!(
                (at - foot).abs() <= 60.0 + 1.0 + bend_m,
                "the house {} stays within 60 m of its foot {}: {}",
                i,
                foot,
                at
            );
            // nobody overlaps anybody, and no door of one is blocked by another, either way round
            for other in &placed {
                prop_assert!(
                    overlap_area(&rect, &other.rect) < 0.01,
                    "nobody overlaps: {:?} on {:?}",
                    rect,
                    other.rect
                );
                for door in &other.doors {
                    prop_assert!(
                        push(door, &rect, 0.0).is_none(),
                        "the door {:?} of a house of {} m is free: {:?}",
                        door,
                        other.path,
                        rect
                    );
                }
                for door in fronts(&model.shape, *centre, *yaw) {
                    prop_assert!(
                        push(&door, &other.rect, 0.0).is_none(),
                        "the door {:?} of the house {} is free: {:?}",
                        door,
                        i,
                        other.rect
                    );
                }
            }
            placed.push(Held {
                model,
                rect,
                centre: *centre,
                yaw: *yaw,
                path: model.path.as_str(),
                zero_m: seat.zero_m,
                doors: fronts(&model.shape, *centre, *yaw),
            });
        }
        // a house stands on gentle ground without walls to push it, so that none of this passes on nothing
        if walls.is_empty() {
            prop_assert!(
                !placed.is_empty(),
                "at least one house stands on gentle ground: {:?}",
                built
            );
        }
        // every seat holds on the finished ground, with the height its own `Build` carries
        let (done, _) = ground.finish();
        for one in &placed {
            let parts = [Placed {
                model: one.model,
                at: zero_at(&one.model.shape, one.centre, one.yaw),
                yaw: one.yaw,
            }];
            prop_assert!(
                check(&done, &parts, one.zero_m).is_none(),
                "the ground holds the house at {:?}: {:?}",
                one.centre,
                check(&done, &parts, one.zero_m)
            );
        }
        // the same for a shuffled input
        let mut space = before.clone();
        let mut ground = ground_before.clone();
        let mixed = shuffled(&houses, 7);
        let again = place_side(&mixed, &front, &mut space, &mut ground, &set);
        for (i, build) in again.iter().enumerate() {
            let j = houses
                .iter()
                .position(|one| (one.house.worth - mixed[i].house.worth).abs() < 1e-9)
                .expect("a house of the input");
            let one = built.get(j).expect("a house");
            prop_assert_eq!(
                stood(build).map(|(centre, _)| (centre.0.to_bits(), centre.1.to_bits())),
                stood(one).map(|(centre, _)| (centre.0.to_bits(), centre.1.to_bits())),
                "the house {} stands in the same place for a shuffled input",
                j
            );
            prop_assert_eq!(model_of(build), model_of(one));
        }
    }
}

/// A house that stands, as the property test looks at it.
struct Held<'a> {
    model: &'a BuildingModel,
    rect: Rect,
    centre: Point,
    yaw: f64,
    path: &'a str,
    zero_m: f64,
    doors: Vec<Rect>,
}

/// A whole number as a number of the map.
fn num(i: usize) -> f64 {
    f64::from(u32::try_from(i).unwrap_or(0))
}

#[test]
fn a_house_the_row_moved_looks_for_ground_around_its_own_foot() {
    // five 10 m houses that all want to stand at 100 m, 4 m apart: the row spreads them over 56 m and puts the last of them
    // 28 m past its foot. The ground takes a house only in a wide window at the row and in one 55 m from the foot of the
    // last: that one must be found, though the row put the house far from its foot
    let bed = straight(190.0);
    let mut space = bed.space();
    let front = bed.front(1, &space).expect("a front of the street");
    let models = [model("a.p3d", 10.0, 8.0, 1.8)];
    let set = ModelSet::new(&models);
    let houses: Vec<SideHouse<'_>> = (0..5)
        .map(|n| house(&models[0], 100.0, 100.0 - 10.0 * f64::from(n)))
        .collect();
    let as_row_houses: Vec<RowHouse<'_>> = houses.iter().map(as_row).collect();
    let by_row = row(&as_row_houses, &front, &space);
    let at_row: Vec<f64> = by_row
        .iter()
        .filter_map(|one| one.as_ref().ok())
        .map(|stand| stand.at_m)
        .collect();
    assert_eq!(at_row.len(), 5, "{by_row:?}");
    assert!(
        (at_row[4] - 128.0).abs() < 1.5,
        "the row puts the last of them at 128 m: {at_row:?}"
    );
    // a stair of 20 m every 6 m takes no house of 10 m, and the two windows are flat
    let hm = terrain(SIDE_M, CELL_M, |x, _| {
        if (60.0..124.0).contains(&x) || (40.0..64.0).contains(&x) {
            0.0
        } else {
            20.0 * (x / 6.0).floor()
        }
    });
    let mut ground = Ground::new(&hm, &free(&hm));
    let built = place_side(&houses, &front, &mut space, &mut ground, &set);
    for (n, build) in built.iter().enumerate().take(4) {
        let stood_at = stood(build).unwrap_or_else(|| panic!("{n} lost: {build:?}"));
        assert!(
            (stood_at.0.0 - at_row[n]).abs() < 1.5,
            "{n} stands where the row put it: {} against {}",
            stood_at.0.0,
            at_row[n]
        );
    }
    let last = stood(&built[4]).unwrap_or_else(|| {
        panic!(
            "the house the row put at 128 m found no ground 55 m from its foot: {:?}",
            built[4]
        )
    });
    assert!(
        (40.0..64.0).contains(&last.0.0),
        "the last one stands in the window around its foot: {}",
        last.0.0
    );
}
