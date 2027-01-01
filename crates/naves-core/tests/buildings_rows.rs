// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of houses along a street (design 6.7, step 2): the places nearest to the wanted ones, the side of the
//! street as it was built with its free parts, and the houses beside it.
//!
//! Positions are metres east and north of the south-west corner of the map. The map is 1:1, where a map metre is a real
//! metre, so the figures of the design can be read here directly.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    reason = "test code; failing loudly is the point, and the numbers are small"
)]

use std::collections::BTreeMap;

use naves_core::buildings::{
    Entrance, EntranceKind, Front, NoStand, Obstacle, RowHouse, RowItem, Shape, Space, Stand,
    front, places, row,
};
use naves_core::features::{Feature, Source, classify};
use naves_core::flat::{Point, Rect, push};
use naves_core::roadnet::{RoadGraph, Stretch, build_graph};
use naves_core::surround::{BuiltLine, Followers, KeepKind, LineKind, Outline, Surroundings};
use proptest::prelude::*;

const MAP_M: f64 = 2048.0;
const EAST: Point = (1.0, 0.0);
const SOUTH: Point = (0.0, -1.0);

/// How far from the edge of a road a house keeps, as the design puts it: 2 m, and 3 m at a main road.
const AWAY_M: f64 = 2.0;
const AWAY_MAIN_M: f64 = 3.0;

/// A model with its rectangle around its zero, its long side east and a door in the middle of its south side.
fn model(width: f64, depth: f64) -> Shape {
    let (a, b) = (width / 2.0, depth / 2.0);
    Shape {
        rect: Rect {
            centre: (0.0, 0.0),
            along: EAST,
            half: (a, b),
        },
        outline: vec![(-a, -b), (a, -b), (a, b), (-a, b)],
        height: 6.0,
        depth: 1.8,
        floor: Some(0.1),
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

/// The real building of a house of `width` by `depth` metres, the way OpenStreetMap draws it.
fn wall(width: f64, depth: f64) -> Rect {
    Rect {
        centre: (0.0, 0.0),
        along: EAST,
        half: (width / 2.0, depth / 2.0),
    }
}

/// A house: the model, its wish on the street, the real distance to the road and its worth.
fn house(shape: &Shape, along_m: f64, away_m: f64, worth: f64, row_house: bool) -> RowHouse<'_> {
    RowHouse {
        shape,
        along_m,
        away_m,
        wall: wall(2.0 * shape.rect.half.0, 2.0 * shape.rect.half.1),
        worth,
        row_house,
    }
}

/// A house whose real building lies with its long side along the road at its wish, as OpenStreetMap draws the houses of
/// a street: the model turns with the road, so its wall is parallel to the road wherever it stands.
fn house_beside<'a>(
    line: &[Point],
    shape: &'a Shape,
    along_m: f64,
    away_m: f64,
    worth: f64,
    row_house: bool,
) -> RowHouse<'a> {
    let at = along(line, along_m);
    let heading = road_angle(line, at);
    RowHouse {
        shape,
        along_m,
        away_m,
        wall: Rect {
            centre: at,
            along: (heading.cos(), heading.sin()),
            half: shape.rect.half,
        },
        worth,
        row_house,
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

    /// A way of the graph and of the surroundings: `points` drawn between `nodes`, the `runs` built of it, and whether
    /// what was built is a main road whatever the family says.
    fn way(
        &mut self,
        way: i64,
        highway: &str,
        nodes: &[i64],
        points: &[Point],
        runs: &[Vec<Point>],
        main: bool,
    ) -> &mut Self {
        let tags = BTreeMap::from([("highway".to_string(), highway.to_string())]);
        self.features.push(Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: Source::Osm,
            kind: classify(&tags).expect("a road"),
            points: points.to_vec(),
            nodes: nodes.to_vec(),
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
            original: points.to_vec(),
            built: runs.to_vec(),
            half_width_m: 3.5,
            unpaved: false,
            main: main || matches!(highway, "motorway" | "trunk" | "primary" | "secondary"),
        });
        self
    }

    /// A street of one way, drawn as `drawn`, of which `built` was built: `None` for nothing.
    fn street(
        &mut self,
        way: i64,
        highway: &str,
        drawn: &[Point],
        built: Option<&[Point]>,
    ) -> &mut Self {
        let nodes: Vec<i64> = (0..drawn.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap_or(0))
            .collect();
        let runs: Vec<Vec<Point>> = built.map(|run| vec![run.to_vec()]).unwrap_or_default();
        self.way(way, highway, &nodes, drawn, &runs, false)
    }

    /// A water bank along `line`, `half_m` wide.
    fn water(&mut self, line: &[Point], half_m: f64) -> &mut Self {
        self.around.kept.push(kept(
            KeepKind::WaterBank,
            Outline::Strip {
                line: line.to_vec(),
                half_m,
            },
        ));
        self
    }

    fn followers(&self) -> Followers {
        Followers::new(&self.around)
    }

    fn space(&self) -> Space {
        Space::new(&self.around, MAP_M)
    }

    /// The stretch of way `way`.
    fn stretch(&self, way: i64) -> &Stretch {
        self.graph
            .stretches
            .iter()
            .find(|s| s.made_of().contains(&way))
            .expect("a stretch of the way")
    }

    /// The side of way `way`: `left` in the direction it is drawn.
    fn side(&self, way: i64, left: bool) -> naves_core::buildings::SideId {
        naves_core::buildings::SideId {
            stretch: self.stretch(way).id.clone(),
            left,
        }
    }

    fn front(&self, way: i64, left: bool) -> Option<Front> {
        front(
            &self.side(way, left),
            self.stretch(way),
            &self.followers(),
            &self.space(),
        )
    }
}

/// A shape the surroundings keep free.
fn kept(kind: KeepKind, outline: Outline) -> naves_core::surround::KeptShape {
    naves_core::surround::KeptShape {
        kind,
        outline,
        trees_m: 0.0,
        bushes_m: 0.0,
        crown_air_m: None,
        way: None,
    }
}

/// The place `at_m` along a polyline, in map metres.
fn along(line: &[Point], at_m: f64) -> Point {
    let mut run = 0.0;
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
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
    line.last().copied().unwrap_or((f64::NAN, f64::NAN))
}

/// An arc of `radius_m` about `centre` from `from_deg` to `to_deg`, counter-clockwise, in `steps` points.
fn arc(centre: Point, radius_m: f64, from_deg: f64, to_deg: f64, steps: usize) -> Vec<Point> {
    (0..=steps)
        .map(|i| {
            let share = if steps > 0 {
                i as f64 / steps as f64
            } else {
                0.0
            };
            let deg = from_deg + share * (to_deg - from_deg);
            let rad = deg.to_radians();
            (
                centre.0 + radius_m * rad.cos(),
                centre.1 + radius_m * rad.sin(),
            )
        })
        .collect()
}

/// The distance from `p` to the polyline `line`, in map metres.
fn away_from(line: &[Point], p: Point) -> f64 {
    line.windows(2)
        .map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            let way = (b.0 - a.0, b.1 - a.1);
            let square = way.0 * way.0 + way.1 * way.1;
            let share = if square > 0.0 {
                (((p.0 - a.0) * way.0 + (p.1 - a.1) * way.1) / square).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (p.0 - (a.0 + share * way.0)).hypot(p.1 - (a.1 + share * way.1))
        })
        .fold(f64::INFINITY, f64::min)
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

/// The direction of the segment of `line` nearest to `p`, in radians counter-clockwise from east.
fn road_angle(line: &[Point], p: Point) -> f64 {
    let mut best = (f64::INFINITY, 0.0_f64);
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let way = (b.0 - a.0, b.1 - a.1);
        let square = way.0 * way.0 + way.1 * way.1;
        let share = if square > 0.0 {
            (((p.0 - a.0) * way.0 + (p.1 - a.1) * way.1) / square).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let apart = (p.0 - (a.0 + share * way.0)).hypot(p.1 - (a.1 + share * way.1));
        if apart < best.0 {
            best = (apart, way.1.atan2(way.0));
        }
    }
    best.1
}

/// How far a rectangle is turned against a road of the given direction, in degrees, from 0 to 45: a wall of the house is
/// parallel to the road when this is 0.
fn off_the_road(rect: &Rect, angle: f64) -> f64 {
    let own = rect.along.1.atan2(rect.along.0);
    let quarter = std::f64::consts::FRAC_PI_2;
    let diff = (own - angle).rem_euclid(quarter);
    diff.min(quarter - diff).to_degrees()
}

/// How near the nearest node of `line` is to `p`, in map metres: at a corner no single direction speaks for the road.
fn near_a_node(line: &[Point], p: Point) -> f64 {
    line.iter()
        .map(|&node| (p.0 - node.0).hypot(p.1 - node.1))
        .fold(f64::INFINITY, f64::min)
}

/// The houses in a shuffled order, by a fixed seed: the rows must not depend on the order of their input.
fn shuffled<'a>(houses: &[RowHouse<'a>], seed: u64) -> Vec<RowHouse<'a>> {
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

/// Two houses of five metres along a front: the items of [`places`].
fn items(wishes: &[f64], half_m: f64) -> Vec<RowItem> {
    wishes
        .iter()
        .map(|&wish_m| RowItem {
            wish_m,
            half_m,
            worth: 1.0,
            row_house: false,
        })
        .collect()
}

// ---------------------------------------------------------------- places

#[test]
fn wishes_that_fit_are_kept() {
    let found = places(&items(&[20.0, 40.0, 60.0], 4.0), &[4.0, 4.0], 0.0, 80.0)
        .expect("three houses fit on 80 m");
    assert_eq!(found.len(), 3);
    for (at, wish) in found.iter().zip([20.0, 40.0, 60.0]) {
        assert!(
            (at - wish).abs() < 1e-9,
            "a house that fits keeps its wish: {at} against {wish}"
        );
    }
}

#[test]
fn crowded_wishes_are_shared_evenly() {
    // 2 + 2 + 4 between neighbours: the least squares share them out, they do not stay at their wishes
    let found = places(&items(&[20.0, 20.5, 21.0], 2.0), &[4.0, 4.0], 10.0, 40.0)
        .expect("three houses fit on 30 m");
    // their mean takes back the half widths and the gaps before each of them: 20, 20.5 and 21 want 20, 12.5 and 5
    // once that is subtracted, and their mean 12.5 is the place of all three
    let shared = (20.0 + 12.5 + 5.0) / 3.0;
    for (at, want) in found.iter().zip([shared, shared + 8.0, shared + 16.0]) {
        assert!(
            (at - want).abs() < 1e-9,
            "the wishes are pooled at their mean: {found:?}"
        );
    }
}

#[test]
fn the_row_stays_inside_its_part() {
    let all = items(&[5.0, 5.0, 5.0], 3.0);
    let found = places(&all, &[4.0, 4.0], 10.0, 40.0).expect("three houses fit on 30 m");
    assert!(
        found[0] - 3.0 >= 10.0 - 1e-9,
        "the first house is inside the part: {found:?}"
    );
    assert!(
        found[2] + 3.0 <= 40.0 + 1e-9,
        "the last house is inside the part: {found:?}"
    );
    for pair in found.windows(2) {
        assert!(
            pair[1] - pair[0] >= 6.0 + 4.0 - 1e-9,
            "the order and the gaps hold: {found:?}"
        );
    }
}

#[test]
fn row_houses_touch() {
    // two row houses at the ends of a part of 16 m: no gap between them, so they stand wall to wall
    let both = vec![
        RowItem {
            wish_m: 5.0,
            half_m: 4.0,
            worth: 1.0,
            row_house: true,
        },
        RowItem {
            wish_m: 5.0,
            half_m: 4.0,
            worth: 1.0,
            row_house: true,
        },
    ];
    let found = places(&both, &[0.0], 0.0, 16.0).expect("two row houses fit on 16 m");
    assert!(
        (found[1] - found[0] - 8.0).abs() < 1e-9,
        "two row houses stand wall to wall: {found:?}"
    );
}

proptest! {
    /// The exact solution is no worse than a search over a grid of 0.25 m, and it is exact when the search can be.
    #[test]
    fn places_equals_brute_force(
        wishes in prop::collection::vec(-4.0_f64..24.0, 1..=5),
        halves in prop::collection::vec(0.5_f64..4.0, 1..=5),
        raw_gaps in prop::collection::vec(0.0_f64..4.0, 1..=5),
    ) {
        let n = wishes.len().min(halves.len());
        let items: Vec<RowItem> = (0..n)
            .map(|i| RowItem {
                wish_m: wishes[i],
                half_m: halves[i],
                worth: 1.0,
                row_house: false,
            })
            .collect();
        let gaps: Vec<f64> = (0..n.saturating_sub(1))
            .map(|i| raw_gaps.get(i).copied().unwrap_or(0.0))
            .collect();
        let (from, to) = (0.0, 40.0);
        let Some(found) = places(&items, &gaps, from, to) else {
            return Ok(());
        };
        // the order, the gaps and the bounds hold
        for (i, item) in items.iter().enumerate() {
            prop_assert!(found[i] - item.half_m >= from - 1e-9, "inside the part at the start");
            prop_assert!(found[i] + item.half_m <= to + 1e-9, "inside the part at the end");
        }
        for (i, gap) in gaps.iter().enumerate() {
            prop_assert!(
                found[i + 1] - found[i] >= items[i].half_m + items[i + 1].half_m + gap - 1e-9,
                "the gap between {i} and {} holds", i + 1
            );
        }
        // the search on the grid of 0.25 m is never better
        let step = 0.25;
        let grid: Vec<f64> = (0..=160_u32)
            .map(|at| from + step * f64::from(at))
            .take_while(|place| *place <= to + 1e-9)
            .collect();
        let count = grid.len();
        let cost = |places: &[f64]| -> f64 {
            places
                .iter()
                .zip(&items)
                .map(|(at, item)| (at - item.wish_m).powi(2))
                .sum()
        };
        // the cost of the first, second, ... house that stands at `at`
        let mut best = vec![f64::INFINITY; count];
        for (i, item) in items.iter().enumerate() {
            let mut next = vec![f64::INFINITY; count];
            for (at, &place) in grid.iter().enumerate() {
                if place - item.half_m < from - 1e-9 || place + item.half_m > to + 1e-9 {
                    continue;
                }
                let own = (place - item.wish_m).powi(2);
                if i == 0 {
                    next[at] = own;
                    continue;
                }
                let least = grid.iter().take(at).enumerate().fold(
                    f64::INFINITY,
                    |least: f64, (before, &earlier)| {
                        if earlier + items[i - 1].half_m + item.half_m + gaps[i - 1] > place + 1e-9
                        {
                            return least;
                        }
                        least.min(best[before])
                    },
                );
                next[at] = least + own;
            }
            best = next;
        }
        let searched = best.iter().copied().fold(f64::INFINITY, f64::min);
        prop_assert!(
            cost(&found) <= searched + 1e-9,
            "the exact solution is no worse than the search: {} against {}",
            cost(&found),
            searched
        );
    }

    /// Whatever the wishes are, the order and the gaps of the row hold, and it stays in its part.
    #[test]
    fn order_and_gaps_hold(
        wishes in prop::collection::vec(-40.0_f64..80.0, 0..=6),
        halves in prop::collection::vec(0.0_f64..6.0, 0..=6),
        raw_gaps in prop::collection::vec(0.0_f64..6.0, 0..=6),
    ) {
        let n = wishes.len().min(halves.len());
        let items: Vec<RowItem> = (0..n)
            .map(|i| RowItem {
                wish_m: wishes[i],
                half_m: halves[i],
                worth: 1.0,
                row_house: false,
            })
            .collect();
        let gaps: Vec<f64> = (0..n.saturating_sub(1))
            .map(|i| raw_gaps.get(i).copied().unwrap_or(0.0))
            .collect();
        let Some(found) = places(&items, &gaps, 0.0, 30.0) else {
            return Ok(());
        };
        prop_assert_eq!(found.len(), n);
        for i in 1..n {
            prop_assert!(
                found[i] >= found[i - 1] - 1e-9,
                "the row keeps the order of the wishes: {found:?}"
            );
            prop_assert!(
                found[i] - found[i - 1] >= items[i].half_m + items[i - 1].half_m + gaps[i - 1] - 1e-9,
                "the row keeps the gaps: {found:?}"
            );
        }
    }
}

// ---------------------------------------------------------------- front

#[test]
fn a_street_that_was_not_built_has_no_front() {
    let mut bed = Bed::new();
    bed.street(1, "residential", &[(100.0, 300.0), (400.0, 300.0)], None);
    assert!(
        bed.front(1, true).is_none(),
        "no line was built, so the side has no front"
    );
}

#[test]
fn a_crossing_road_cuts_the_front() {
    let mut bed = Bed::new();
    bed.street(
        1,
        "residential",
        &[(100.0, 300.0), (400.0, 300.0)],
        Some(&[(100.0, 300.0), (400.0, 300.0)]),
    );
    bed.street(
        2,
        "residential",
        &[(250.0, 250.0), (250.0, 350.0)],
        Some(&[(250.0, 250.0), (250.0, 350.0)]),
    );
    let front = bed.front(1, true).expect("a front");
    let parts = front.parts();
    assert_eq!(
        parts.len(),
        2,
        "the crossing road cuts the front: {parts:?}"
    );
    assert!(
        parts[0].1 < 155.0 && parts[1].0 > 145.0,
        "the cut is at the crossing at 150 m along the stretch: {parts:?}"
    );
}

#[test]
fn a_church_cuts_the_front_in_two() {
    let mut bed = Bed::new();
    bed.street(
        1,
        "residential",
        &[(100.0, 300.0), (400.0, 300.0)],
        Some(&[(100.0, 300.0), (400.0, 300.0)]),
    );
    let mut space = bed.space();
    // a landmark standing 9 m from the edge of the road, 10 m deep and 20 m wide
    space.take(
        Rect {
            centre: (250.0, 315.5),
            along: EAST,
            half: (10.0, 5.0),
        },
        &[],
        false,
    );
    let front =
        front(&bed.side(1, true), bed.stretch(1), &bed.followers(), &space).expect("a front");
    let parts = front.parts();
    assert_eq!(
        parts.len(),
        2,
        "the church cuts the front in two: {parts:?}"
    );
    assert!(
        parts[0].1 < 145.0 && parts[1].0 > 155.0,
        "the parts end before the church and begin after it: {parts:?}"
    );
}

#[test]
fn a_road_moved_10_m_takes_its_row_along() {
    let mut bed = Bed::new();
    let drawn = [(100.0, 300.0), (400.0, 300.0)];
    let built = [(100.0, 310.0), (400.0, 310.0)];
    bed.street(1, "residential", &drawn, Some(&built));
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = (0..3)
        .map(|i| house(&shape, 50.0 + 40.0 * f64::from(i), AWAY_M, 1.0, false))
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    assert_eq!(found.iter().filter(|one| one.is_ok()).count(), 3);
    for stand in found.iter().filter_map(|one| one.as_ref().ok()) {
        let to_built = away_from(&built, stand.centre);
        let to_drawn = away_from(&drawn, stand.centre);
        assert!(
            (to_built - (3.5 + AWAY_M + 3.0)).abs() < 0.3,
            "the house stands beside the road as built: {to_built} m"
        );
        assert!(
            to_drawn > to_built + 5.0,
            "and not beside the line of OpenStreetMap: {to_drawn} m against {to_built} m"
        );
    }
    let mut order: Vec<f64> = found
        .iter()
        .filter_map(|one| one.as_ref().ok())
        .map(|stand| stand.centre.0)
        .collect();
    order.sort_by(f64::total_cmp);
    assert!(
        order[0] < order[1] && order[1] < order[2],
        "the row keeps its order"
    );
}

#[test]
fn a_road_moved_35_m_too() {
    let mut bed = Bed::new();
    let drawn = [(100.0, 300.0), (400.0, 300.0)];
    let built = [(100.0, 335.0), (400.0, 335.0)];
    bed.street(1, "residential", &drawn, Some(&built));
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = (0..2)
        .map(|i| house(&shape, 60.0 + 50.0 * f64::from(i), AWAY_M, 1.0, false))
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    for stand in found.iter().filter_map(|one| one.as_ref().ok()) {
        assert!(
            (away_from(&built, stand.centre) - (3.5 + AWAY_M + 3.0)).abs() < 0.3,
            "35 m of a moved road is still within the search of 40 m"
        );
    }
    assert_eq!(found.iter().filter(|one| one.is_ok()).count(), 2);
}

// ---------------------------------------------------------------- row

/// A straight street 300 m long from (100, 300) east, with the houses on its north side.
fn straight() -> Bed {
    let mut bed = Bed::new();
    let run = [(100.0, 300.0), (400.0, 300.0)];
    bed.street(1, "residential", &run, Some(&run));
    bed
}

#[test]
fn the_door_faces_the_street() {
    let bed = straight();
    let shape = model(8.0, 6.0);
    let houses = vec![house(&shape, 150.0, AWAY_M, 1.0, false)];
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let stand = found[0].as_ref().expect("the house stands");
    let doors = naves_core::buildings::fronts(&shape, stand.centre, stand.yaw);
    let door = doors.first().expect("the model has a door");
    assert!(
        door.centre.1 < stand.centre.1,
        "the door is on the side of the street: {} against {}",
        door.centre.1,
        stand.centre.1
    );
    assert!(
        away_from(&[(100.0, 300.0), (400.0, 300.0)], door.centre) < 10.0,
        "and the ground before it is the street's"
    );
}

#[test]
fn a_house_set_far_back_stays_back() {
    let bed = straight();
    let shape = model(8.0, 6.0);
    let houses = vec![house(&shape, 150.0, 10.0, 1.0, false)];
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let stand = found[0].as_ref().expect("the house stands");
    assert!(
        (stand.away_m - 10.0).abs() < 1e-9,
        "a house that stands 10 m back stays there: {}",
        stand.away_m
    );
}

#[test]
fn the_distances_are_evened_out() {
    let bed = straight();
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = [AWAY_M, 5.0, 9.0]
        .iter()
        .enumerate()
        .map(|(i, &away)| house(&shape, 120.0 + 20.0 * i as f64, away, 1.0, false))
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let aways: Vec<f64> = found
        .iter()
        .filter_map(|one| one.as_ref().ok())
        .map(|stand| stand.away_m)
        .collect();
    assert_eq!(aways.len(), 3, "all three stand");
    for pair in aways.windows(2) {
        assert!(
            (pair[1] - pair[0]).abs() <= 2.0 + 1e-9,
            "neighbours differ by at most 2 m: {aways:?}"
        );
    }
    assert!(
        aways[0] > 2.0 + 1e-9,
        "the smaller ones are raised, not the greater lowered: {aways:?}"
    );
}

#[test]
fn at_a_main_road_3_m_stay_free() {
    let mut bed = Bed::new();
    let run = [(100.0, 300.0), (400.0, 300.0)];
    bed.street(1, "trunk", &run, Some(&run));
    let shape = model(8.0, 6.0);
    let houses = vec![house(&shape, 150.0, 1.0, 1.0, false)];
    let front = bed.front(1, true).expect("a front");
    assert!(front.main(), "a trunk is a main road");
    let found = row(&houses, &front, &bed.space());
    let stand = found[0].as_ref().expect("the house stands");
    assert!(
        (stand.away_m - AWAY_MAIN_M).abs() < 1e-9,
        "at a main road a house keeps 3 m: {}",
        stand.away_m
    );
}

#[test]
fn a_river_behind_the_house_brings_it_nearer() {
    let mut bed = straight();
    bed.water(&[(100.0, 320.0), (400.0, 320.0)], 1.0);
    let shape = model(8.0, 6.0);
    let houses = vec![house(&shape, 150.0, 10.0, 1.0, false)];
    let front = bed.front(1, true).expect("a front");
    let space = bed.space();
    let found = row(&houses, &front, &space);
    let stand = found[0].as_ref().expect("the house stands nearer the road");
    assert!(
        stand.away_m < 10.0,
        "the water behind it brings it nearer: {}",
        stand.away_m
    );
    assert!(
        space
            .conflicts(&stand.rect, false)
            .iter()
            .all(|&(amount, _)| amount <= 0.3),
        "and it stands free at that distance"
    );
}

#[test]
fn on_a_curve_nobody_overlaps() {
    // a curve of 40 m radius, 90 degrees: 63 m of front, and four houses of 10 m with 4 m between them fit into it. A
    // curve of 15 m holds one house of 10 m on its inside (the chord of the inside answers a wider front with less) and
    // the corners of a wide house reach into the road there
    let circle = (400.0, 400.0);
    let drawn = arc(circle, 40.0, 180.0, 270.0, 40);
    let mut bed = Bed::new();
    bed.street(1, "residential", &drawn, Some(&drawn));
    let shape = model(10.0, 6.0);
    let space = bed.space();
    let mut fronts: Vec<(bool, Front)> = Vec::new();
    for left in [true, false] {
        fronts.push((left, bed.front(1, left).expect("a front")));
    }
    for (left, front) in &fronts {
        let steps: Vec<f64> = (0..4).map(|i| 10.0 + 15.0 * f64::from(i)).collect();
        let houses: Vec<RowHouse<'_>> = steps
            .iter()
            .map(|&at| house(&shape, at, AWAY_M, 1.0, false))
            .collect();
        let found = row(&houses, front, &space);
        let stands: Vec<&Stand> = found.iter().filter_map(|one| one.as_ref().ok()).collect();
        assert_eq!(
            stands.len(),
            steps.len(),
            "the houses stand on the curve (left {left}): {found:?}"
        );
        for (i, a) in stands.iter().enumerate() {
            for b in stands.iter().skip(i + 1) {
                assert!(
                    gap_m(&a.rect, &b.rect) >= 4.0 - 0.3 - 1e-9,
                    "two houses of a curve keep their gap (left {left}): {} m",
                    gap_m(&a.rect, &b.rect)
                );
            }
        }
    }
}

#[test]
fn an_overfull_part_loses_the_least_worth() {
    // a street of 40 m: three houses of 10 m with 4 m between them (38 m) fit, five never do
    let mut bed = Bed::new();
    let run = [(100.0, 300.0), (140.0, 300.0)];
    bed.street(1, "residential", &run, Some(&run));
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = (0..5)
        .map(|i| {
            house(
                &shape,
                2.0 * f64::from(i),
                AWAY_M,
                10.0 + f64::from(i),
                false,
            )
        })
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let dropped: Vec<usize> = found
        .iter()
        .enumerate()
        .filter(|(_, one)| one.is_err())
        .map(|(i, _)| i)
        .collect();
    assert!(
        !dropped.is_empty(),
        "five houses of 10 m do not fit into one crowded part"
    );
    for &i in &dropped {
        for (j, one) in found.iter().enumerate() {
            if one.is_ok() {
                assert!(
                    houses[i].worth <= houses[j].worth,
                    "the least worth goes first: house {i} (worth {}) went, {j} stands with {}",
                    houses[i].worth,
                    houses[j].worth
                );
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// On a bent street with obstructions and houses: nobody overlaps, nobody stands in an obstruction, the order of
    /// reality holds, and the order of the input does not matter.
    #[test]
    fn a_bent_street_keeps_its_row(
        bends in prop::collection::vec(-0.8_f64..0.8, 3..=6),
        wishes in prop::collection::vec(0.0_f64..180.0, 1..=7),
        halves in prop::collection::vec(2.0_f64..5.0, 1..=7),
        aways in prop::collection::vec(0.0_f64..12.0, 1..=7),
        walls in prop::collection::vec((0.0_f64..14.0, 0.0_f64..120.0), 0..=3),
    ) {
        // a street that bends, 20 m a piece
        let mut drawn = vec![(100.0, 300.0)];
        let mut heading = 0.0_f64;
        for &bend in &bends {
            heading += bend;
            let last = *drawn.last().expect("a point");
            drawn.push((last.0 + 20.0 * heading.cos(), last.1 + 20.0 * heading.sin()));
        }
        let mut bed = Bed::new();
        bed.street(1, "residential", &drawn.clone(), Some(&drawn));
        let mut space = bed.space();
        for &(away, at) in &walls {
            let at = at.min(100.0);
            let p = along(&drawn, at);
            // a wall of a house of someone else, 6 m across, at `away` from the line's side
            space.take(
                Rect {
                    centre: (p.0, p.1 + 3.5 + away + 3.0),
                    along: EAST,
                    half: (6.0, 3.0),
                },
                &[],
                false,
            );
        }
        let Some(front) = front(&bed.side(1, true), bed.stretch(1), &bed.followers(), &space) else {
            return Ok(());
        };
        let n = wishes.len().min(halves.len()).min(aways.len());
        let shape = model(8.0, 6.0);
        let houses: Vec<RowHouse<'_>> = (0..n)
            .map(|i| RowHouse {
                shape: &shape,
                along_m: wishes[i],
                away_m: aways[i],
                wall: Rect {
                    centre: along(&drawn, wishes[i]),
                    along: {
                        let heading = road_angle(&drawn, along(&drawn, wishes[i]));
                        (heading.cos(), heading.sin())
                    },
                    half: (halves[i].max(0.0) + 2.0, 3.0),
                },
                worth: 1.0,
                row_house: false,
            })
            .collect();
        let found = row(&houses, &front, &space);
        let stands: Vec<&Stand> = found.iter().filter_map(|one| one.as_ref().ok()).collect();
        for (i, a) in stands.iter().enumerate() {
            prop_assert!(
                space.conflicts(&a.rect, false).iter().all(|&(amount, _)| amount <= 0.5),
                "nobody stands in an obstruction: {:?}",
                space.conflicts(&a.rect, false)
            );
            for b in stands.iter().skip(i + 1) {
                prop_assert!(
                    gap_m(&a.rect, &b.rect) >= 4.0 - 0.5 - 1e-9,
                    "nobody overlaps: {} m",
                    gap_m(&a.rect, &b.rect)
                );
            }
        }
        // the order of reality holds inside each part; a house that was handed on joins there by its wish
        let kept: Vec<(usize, f64)> = found
            .iter()
            .enumerate()
            .filter_map(|(i, one)| one.as_ref().ok().map(|stand| (i, stand.at_m)))
            .collect();
        for (i, &(a, at_a)) in kept.iter().enumerate() {
            for &(b, at_b) in kept.iter().skip(i + 1) {
                let together = front.parts().iter().any(|&(from, to)| {
                    from - 1e-9 <= at_a && at_a <= to + 1e-9 && from - 1e-9 <= at_b && at_b <= to + 1e-9
                });
                if together && wishes[a] < wishes[b] - 1e-9 {
                    prop_assert!(
                        at_a <= at_b + 1e-9,
                        "inside a part the row keeps the order of the wishes: {} at {} before {} at {}",
                        wishes[a], at_a, wishes[b], at_b
                    );
                }
            }
        }
        // a wall is parallel to the road at the foot of each house: the road there, not the piece nearest to the
        // middle of the house, which at a bend may be the other one
        for stand in &stands {
            let foot = along(&drawn, stand.at_m);
            if near_a_node(&drawn, foot) > 2.0 {
                let angle = road_angle(&drawn, foot);
                prop_assert!(
                    off_the_road(&stand.rect, angle) <= 1.0,
                    "a wall is parallel to the road at {}: {} degrees off",
                    stand.at_m, off_the_road(&stand.rect, angle)
                );
            }
        }
        // the same for a shuffled input: the same places, the same houses
        let turned = shuffled(&houses, 7);
        let again = row(&turned, &front, &space);
        let mut first: Vec<(f64, f64, f64)> = found
            .iter()
            .filter_map(|one| one.as_ref().ok())
            .map(|stand| (stand.at_m, stand.away_m, stand.yaw))
            .collect();
        let mut second: Vec<(f64, f64, f64)> = again
            .iter()
            .filter_map(|one| one.as_ref().ok())
            .map(|stand| (stand.at_m, stand.away_m, stand.yaw))
            .collect();
        first.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        second.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        prop_assert_eq!(first, second, "the order of the input does not matter");
    }
}

// ---------------------------------------------------------------- fix round 1

#[test]
fn a_house_on_a_curve_keeps_its_wall_parallel_to_the_road() {
    // a curve of 20 m: the road turns by 120 degrees over the piece, so the wished place and the foot of a pushed house
    // look along different directions
    let circle = (400.0, 400.0);
    let drawn = arc(circle, 20.0, 180.0, 300.0, 40);
    let mut bed = Bed::new();
    bed.street(1, "residential", &drawn.clone(), Some(&drawn));
    let shape = model(8.0, 6.0);
    for left in [true, false] {
        let front = bed.front(1, left).expect("a front");
        // two houses want the same place of a curve of 40 m, so they are pushed apart along it: the one that moves is
        // 14 m from its wish where the road turns by 20 degrees
        let houses: Vec<RowHouse<'_>> = [20.0, 20.0]
            .iter()
            .map(|&at| house_beside(&drawn, &shape, at, AWAY_M, 1.0, false))
            .collect();
        let found = row(&houses, &front, &bed.space());
        let stands: Vec<&Stand> = found.iter().filter_map(|one| one.as_ref().ok()).collect();
        assert!(
            stands.len() == houses.len(),
            "both houses stand (left {left}): {found:?}"
        );
        // both want 20 m and are 8 m wide with 4 m between them: they are pushed 6 m each, and on the inside of the
        // curve further than that, where a wider front answers with less of a chord
        assert!(
            stands.iter().all(|stand| (stand.at_m - 20.0).abs() > 5.0),
            "and each of them was pushed along the curve (left {left}): {:?}",
            stands.iter().map(|stand| stand.at_m).collect::<Vec<_>>()
        );
        for stand in stands {
            let foot = along(&drawn, stand.at_m);
            if near_a_node(&drawn, foot) <= 1.0 {
                continue;
            }
            let angle = road_angle(&drawn, foot);
            assert!(
                off_the_road(&stand.rect, angle) <= 1.0,
                "a wall is parallel to the road at the foot of the house (left {left}): {} degrees",
                off_the_road(&stand.rect, angle)
            );
            let doors = naves_core::buildings::fronts(&shape, stand.centre, stand.yaw);
            let door = doors.first().expect("the model has a door");
            assert!(
                away_from(&drawn, door.centre) < away_from(&drawn, stand.centre),
                "and its door still faces the road (left {left})"
            );
        }
    }
}

#[test]
fn a_street_of_three_ways_has_one_front() {
    let mut bed = Bed::new();
    let runs: Vec<Vec<Point>> = [
        (100.0, 300.0),
        (200.0, 300.0),
        (300.0, 300.0),
        (400.0, 300.0),
    ]
    .windows(2)
    .map(|pair| vec![pair[0], pair[1]])
    .collect();
    for (at, run) in runs.iter().enumerate() {
        let first = i64::try_from(at).expect("a small number") + 1;
        let nodes = [first, first + 1];
        let points: Vec<Point> = run.clone();
        bed.way(
            first,
            "residential",
            &nodes,
            &points,
            std::slice::from_ref(run),
            false,
        );
    }
    assert_eq!(
        bed.graph.stretches.len(),
        1,
        "the three ways are one stretch"
    );
    let front = bed.front(1, true).expect("a front");
    assert!(
        (front.length_m() - 300.0).abs() < 3.0,
        "the front runs the whole street: {} m",
        front.length_m()
    );
    let parts = front.parts();
    let free: f64 = parts.iter().map(|&(from, to)| to - from).sum();
    assert!(
        free > 290.0,
        "and it is one part of its length: {parts:?} of {} m",
        front.length_m()
    );
}

#[test]
fn a_moved_street_with_a_corner_keeps_its_front() {
    let drawn = [(100.0, 300.0), (250.0, 300.0), (250.0, 450.0)];
    let built = [(100.0, 310.0), (250.0, 310.0), (250.0, 450.0)];
    let mut bed = Bed::new();
    bed.street(1, "residential", &drawn, Some(&built));
    for left in [true, false] {
        let front = bed.front(1, left).expect("a front");
        assert!(
            front.length_m() > 280.0,
            "the front goes round the corner (left {left}): {} m of 290",
            front.length_m()
        );
        // a place at the corner is a place of the front and not the end of a piece before it
        let corner = front.foot(150.0).expect("a place at the corner");
        assert!(
            (corner - 150.0).abs() < 2.0,
            "the front goes on over the corner (left {left}): {corner} of 150"
        );
        let parts = front.parts();
        let free: f64 = parts.iter().map(|&(from, to)| to - from).sum();
        assert!(
            free > 250.0,
            "the parts cover both pieces of the street (left {left}): {parts:?}"
        );
    }
    // on the inside of the corner the other leg of the road is 8 m of probe away: a house has no room right there
    let outside = bed.front(1, false).expect("a front");
    assert_eq!(
        outside.parts().len(),
        1,
        "on the outside it is one part over the corner: {:?}",
        outside.parts()
    );
}

#[test]
fn a_street_built_in_two_pieces_has_parts_in_both_and_none_between() {
    let drawn = [(100.0, 300.0), (400.0, 300.0)];
    let first = vec![(100.0, 300.0), (200.0, 300.0)];
    let second = vec![(300.0, 300.0), (400.0, 300.0)];
    let mut bed = Bed::new();
    bed.way(1, "residential", &[1, 2], &drawn, &[first, second], false);
    let front = bed.front(1, true).expect("a front");
    let parts = front.parts();
    assert_eq!(parts.len(), 2, "a part in each piece: {parts:?}");
    assert!(
        parts[0].1 < 105.0 && parts[1].0 > 195.0,
        "and none in the hole of 100 m between them: {parts:?}"
    );
    let in_the_hole = front.foot(150.0).expect("a place");
    assert!(
        (in_the_hole - parts[0].1).abs() < 0.6 || (in_the_hole - parts[1].0).abs() < 0.6,
        "a wish in the hole is the nearer end of it: {in_the_hole} against {parts:?}"
    );
}

#[test]
fn a_strip_a_rounding_too_near_does_not_cut_the_front() {
    // a lot whose edge stands 0.05 m inside the distance a house keeps: half the front would go without the tolerance
    // the houses have
    let mut bed = straight();
    bed.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Strip {
            line: vec![(100.0, 314.45), (400.0, 314.45)],
            half_m: 0.1,
        },
    ));
    let front = bed.front(1, true).expect("a front");
    let parts = front.parts();
    let free: f64 = parts.iter().map(|&(from, to)| to - from).sum();
    assert!(
        free > 290.0,
        "a push of five centimetres does not cut the front: {parts:?} of {} m",
        front.length_m()
    );
}

#[test]
fn a_house_a_rounding_too_near_keeps_its_distance() {
    // the lot begins 10.85 m behind the edge of the road and keeps 1 m: a house 6 m deep that stands 4 m back is 0.15 m
    // too near, which is less than the placement leaves anywhere
    let mut bed = straight();
    bed.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Strip {
            line: vec![(100.0, 314.45), (400.0, 314.45)],
            half_m: 0.1,
        },
    ));
    let shape = model(8.0, 6.0);
    let front = bed.front(1, true).expect("a front");
    let found = row(
        &[house(&shape, 150.0, 4.0, 1.0, false)],
        &front,
        &bed.space(),
    );
    let stand = found[0].as_ref().expect("the house stands");
    assert!(
        (stand.away_m - 4.0).abs() < 1e-9,
        "it stays where it is: {}",
        stand.away_m
    );
}

#[test]
fn all_the_distances_within_the_bounds_are_tried() {
    // the water leaves room up to 5 m only, so a house that stands 10 m back has to be tried all the way down to it.
    // It is 12.5 m behind the edge of the road, past the 8 m the probe of a part reaches: a nearer strip would leave no
    // part at all, and no house ever needs to be tried
    let mut bed = straight();
    bed.water(&[(100.0, 318.5), (400.0, 318.5)], 1.0);
    let shape = model(8.0, 6.0);
    let houses = vec![house(&shape, 150.0, 10.0, 1.0, false)];
    let front = bed.front(1, true).expect("a front");
    let space = bed.space();
    let found = row(&houses, &front, &space);
    let stand = found[0]
        .as_ref()
        .expect("the house stands at the distance that is free");
    assert!(
        (stand.away_m - 5.0).abs() < 1e-9,
        "it comes down to the distance that is free: {}",
        stand.away_m
    );
    assert!(
        space
            .conflicts(&stand.rect, false)
            .iter()
            .all(|&(amount, _)| amount <= 0.3),
        "and stands free there"
    );
}

#[test]
fn a_main_line_of_a_small_family_is_a_main_road() {
    let run = [(100.0, 300.0), (400.0, 300.0)];
    let mut bed = Bed::new();
    // a residential road that was built as a main one
    bed.way(1, "residential", &[1, 2], &run, &[run.to_vec()], true);
    let shape = model(8.0, 6.0);
    let houses = vec![house(&shape, 150.0, 1.0, 1.0, false)];
    let front = bed.front(1, true).expect("a front");
    assert!(
        front.main(),
        "the line as built says it is a main road, not only the family"
    );
    let found = row(&houses, &front, &bed.space());
    let stand = found[0].as_ref().expect("the house stands");
    assert!(
        (stand.away_m - 3.0).abs() < 1e-9,
        "a house keeps 3 m from it: {}",
        stand.away_m
    );
}

#[test]
fn a_dropped_house_does_not_stand_in_the_part_it_left() {
    // 40 m of street hold three houses of 10 m with 4 m between them, never five
    let mut bed = Bed::new();
    let run = [(100.0, 300.0), (140.0, 300.0)];
    bed.street(1, "residential", &run, Some(&run));
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = (0..5)
        .map(|i| {
            house(
                &shape,
                2.0 * f64::from(i),
                AWAY_M,
                10.0 + f64::from(i),
                false,
            )
        })
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let stands: Vec<&Stand> = found.iter().filter_map(|one| one.as_ref().ok()).collect();
    assert_eq!(
        stands.len(),
        3,
        "exactly the three that fit stand: {found:?}"
    );
    for stand in stands {
        // half of a house of 8 m is 4 m, so no place lies nearer to an end of the 40 m part
        assert!(
            stand.at_m >= 4.0 - 1e-9 && stand.at_m <= 36.0 + 1e-9,
            "and each stands inside the part: {}",
            stand.at_m
        );
    }
}

#[test]
fn a_house_goes_at_most_60_m_along_the_street() {
    // two parts 200 m apart: the house of the full part may not jump to the far one
    let mut bed = Bed::new();
    let run = [(100.0, 300.0), (500.0, 300.0)];
    bed.street(1, "residential", &run, Some(&run));
    // a lot over the middle of the front, from 35 m to 380 m of the stretch: 35 m of front before it and 20 m after it,
    // 345 m between the two parts
    bed.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Strip {
            line: vec![(135.0, 308.0), (480.0, 308.0)],
            half_m: 5.0,
        },
    ));
    let shape = model(8.0, 6.0);
    // 35 m hold three houses of 8 m with 4 m between them, never five
    let wishes = [18.0, 19.0, 20.0, 21.0, 22.0];
    let houses: Vec<RowHouse<'_>> = wishes
        .iter()
        .map(|&at| house(&shape, at, AWAY_M, 1.0, false))
        .collect();
    let front = bed.front(1, true).expect("a front");
    assert_eq!(front.parts().len(), 2, "two parts: {:?}", front.parts());
    let found = row(&houses, &front, &bed.space());
    for (i, one) in found.iter().enumerate() {
        if let Ok(stand) = one {
            assert!(
                stand.at_m <= wishes.get(i).copied().unwrap_or(0.0) + 60.0,
                "no house goes further than 60 m from its wish: {} for {i}",
                stand.at_m
            );
        }
    }
    assert!(
        found.iter().any(Result::is_err),
        "the ones that do not fit stay without a place: {found:?}"
    );
    assert!(
        found
            .iter()
            .filter_map(|one| one.as_ref().ok())
            .all(|stand| stand.at_m < 60.0),
        "and none of them jumps to the far part: {found:?}"
    );
}

#[test]
fn a_crowd_pushes_no_house_further_than_60_m() {
    // eight houses that all belong to the east end of a street: side by side they reach more than 60 m back from it
    let bed = straight();
    let front = bed.front(1, true).expect("a front");
    let space = bed.space();
    let shape = model(10.0, 8.0);
    let far = front.length_m();
    let houses: Vec<RowHouse<'_>> = (0..8_u32)
        .map(|k| {
            house(
                &shape,
                far - f64::from(k) * 0.1,
                4.0,
                100.0 - f64::from(k),
                false,
            )
        })
        .collect();
    let stands = row(&houses, &front, &space);
    let mut standing = 0;
    for (one, stand) in houses.iter().zip(&stands) {
        let Ok(stand) = stand else { continue };
        let foot = front.foot(one.along_m).expect("a foot");
        assert!(
            (stand.at_m - foot).abs() <= 60.0 + 1e-6,
            "a house of {foot} stands at {}",
            stand.at_m
        );
        standing += 1;
    }
    assert!((4..8).contains(&standing), "{standing} stand: {stands:?}");
}

#[test]
fn the_real_distances_decide_whether_neighbours_are_evened_out() {
    // 5.5 m and 30 m are more than 5 m apart in reality, though the second is held to 10 m
    let bed = straight();
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = [5.5, 30.0]
        .iter()
        .enumerate()
        .map(|(i, &away)| house(&shape, 130.0 + 20.0 * i as f64, away, 1.0, false))
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let aways: Vec<f64> = found
        .iter()
        .filter_map(|one| one.as_ref().ok())
        .map(|stand| stand.away_m)
        .collect();
    assert_eq!(aways.len(), 2, "both stand");
    assert!(
        (aways[0] - 5.5).abs() < 1e-9,
        "the one at 5.5 m is not raised: {aways:?}"
    );
}

#[test]
fn a_landmark_goes_before_the_shed_beside_it() {
    // inside a curve of 12 m two houses cannot both stand: the landmark stays, the shed beside it goes
    let circle = (400.0, 400.0);
    let drawn = arc(circle, 12.0, 200.0, 250.0, 20);
    let mut bed = Bed::new();
    bed.street(1, "residential", &drawn.clone(), Some(&drawn));
    let shape = model(8.0, 6.0);
    // the shed wants the nearer place, the landmark the one 3 m further on: served by place the shed would take the
    // ground, served by worth the landmark does
    let houses = vec![
        house(&shape, 5.0, AWAY_M, 1.0, false),
        house(&shape, 8.0, AWAY_M, 1.0e6, false),
    ];
    let front = bed.front(1, true).expect("a front");
    assert_eq!(front.parts().len(), 1, "one part: {:?}", front.parts());
    let found = row(&houses, &front, &bed.space());
    let stands: Vec<&Stand> = found.iter().filter_map(|one| one.as_ref().ok()).collect();
    assert_eq!(stands.len(), 1, "one of the two stands: {found:?}");
    assert!(
        (found[1].as_ref().is_ok()),
        "and it is the landmark, not the shed: {found:?}"
    );
}

#[test]
fn row_says_why_a_house_has_no_place() {
    let shape = model(8.0, 6.0);
    // a wish that is no number
    let bed = straight();
    let front = bed.front(1, true).expect("a front");
    let space = bed.space();
    let mut odd = house(&shape, 150.0, AWAY_M, 1.0, false);
    odd.along_m = f64::NAN;
    assert_eq!(row(&[odd], &front, &space)[0], Err(NoStand::NotANumber));

    // a front whose parts are gone: a lot over the whole of it
    let mut covered = straight();
    covered.around.kept.push(kept(
        KeepKind::Lot,
        Outline::Strip {
            line: vec![(90.0, 305.0), (410.0, 305.0)],
            half_m: 6.0,
        },
    ));
    let front = covered.front(1, true).expect("a front");
    assert!(front.parts().is_empty(), "the lot takes the front");
    let found = row(
        &[house(&shape, 150.0, AWAY_M, 1.0, false)],
        &front,
        &covered.space(),
    );
    assert_eq!(found[0], Err(NoStand::NoPart));

    // a part that is too short
    let mut short = Bed::new();
    let run = [(100.0, 300.0), (140.0, 300.0)];
    short.street(1, "residential", &run, Some(&run));
    let front = short.front(1, true).expect("a front");
    let houses: Vec<RowHouse<'_>> = (0..5)
        .map(|i| {
            house(
                &shape,
                2.0 * f64::from(i),
                AWAY_M,
                10.0 - f64::from(i),
                false,
            )
        })
        .collect();
    let found = row(&houses, &front, &short.space());
    assert_eq!(
        found[4],
        Err(NoStand::PartFull),
        "the least worth: {found:?}"
    );

    // water behind a house 14 m deep that reaches it at every distance, and farther off than the 8 m of the probe
    let mut wet = straight();
    wet.water(&[(100.0, 318.5), (400.0, 318.5)], 1.0);
    let deep = model(8.0, 14.0);
    let front = wet.front(1, true).expect("a front");
    let found = row(
        &[house(&deep, 150.0, AWAY_M, 1.0, false)],
        &front,
        &wet.space(),
    );
    match &found[0] {
        Err(NoStand::Taken(what)) => assert!(
            what.contains(&Obstacle::Water),
            "the water is what stands in the way: {what:?}"
        ),
        other => panic!("taken, not {other:?}"),
    }
}

#[test]
fn a_pair_that_cannot_be_kept_apart_says_so() {
    // two houses of 10 m on a part of 24 m: they fit with their gap, but inside a curve of 12 m their rectangles cannot
    // be kept apart even when the gap is widened
    let circle = (400.0, 400.0);
    let drawn = arc(circle, 12.0, 200.0, 290.0, 20);
    let mut bed = Bed::new();
    bed.street(1, "residential", &drawn.clone(), Some(&drawn));
    let shape = model(10.0, 6.0);
    let houses = vec![
        house(&shape, 4.0, AWAY_M, 1.0, false),
        house(&shape, 5.0, AWAY_M, 1.0, false),
    ];
    let front = bed.front(1, true).expect("a front");
    assert_eq!(front.parts().len(), 1, "one part: {:?}", front.parts());
    let (from, to) = front.parts()[0];
    assert!(
        to - from < 26.0,
        "the part is tight for two houses of 10 m: {} m",
        to - from
    );
    let found = row(&houses, &front, &bed.space());
    assert!(
        found.contains(&Err(NoStand::Curve)),
        "one says the curve is why not: {found:?}"
    );
}

#[test]
fn a_sample_of_its_own_leaves_no_point_of_the_planned_line_behind() {
    // the road as drawn is built except for two holes of 2 m each with one sample between them: that sample is a run of
    // one and says nothing of a line. The samples after it must still be carried over from their own places on the
    // planned line, so a road that was built as drawn was moved by nothing
    let drawn = [(100.0, 300.0), (400.0, 300.0)];
    let pieces = [
        vec![(100.0, 300.0), (203.0, 300.0)],
        vec![(205.0, 300.0), (207.0, 300.0)],
        vec![(209.0, 300.0), (400.0, 300.0)],
    ];
    let mut bed = Bed::new();
    bed.way(1, "residential", &[1, 2], &drawn, &pieces, false);
    let front = bed.front(1, true).expect("a front");
    // the sample between the two holes is no run of its own
    assert_eq!(front.parts().len(), 2, "{:?}", front.parts());
    for along in [250.0, 280.0, 295.0] {
        let moved = front.moved(along).expect("a place on the front");
        assert!(
            moved.0.hypot(moved.1) < 0.01,
            "at {along} m the road was moved by {moved:?}, though it was built as drawn"
        );
    }
}

#[test]
fn a_raise_runs_back_to_the_houses_before_it_too() {
    // four houses side by side whose real distances to the road are 2, 2, 5 and 9 m: the last one raises the third, the
    // third the second and the second the first, so no two neighbours end up further apart than 2 m
    let bed = straight();
    let shape = model(8.0, 6.0);
    let houses: Vec<RowHouse<'_>> = [AWAY_M, AWAY_M, 5.0, 9.0]
        .iter()
        .enumerate()
        .map(|(i, &away)| house(&shape, 100.0 + 20.0 * i as f64, away, 1.0, false))
        .collect();
    let front = bed.front(1, true).expect("a front");
    let found = row(&houses, &front, &bed.space());
    let aways: Vec<f64> = found
        .iter()
        .filter_map(|one| one.as_ref().ok())
        .map(|stand| stand.away_m)
        .collect();
    assert_eq!(aways.len(), 4, "all four stand");
    for (n, pair) in aways.windows(2).enumerate() {
        assert!(
            (pair[1] - pair[0]).abs() <= 2.0 + 1e-9,
            "the neighbours {n} and {} differ by more than 2 m: {aways:?}",
            n + 1
        );
    }
    // and nothing is lowered for it: the house that stands 9 m back stays 9 m back
    assert!(
        (aways[3] - 9.0).abs() < 1e-9,
        "the farthest back keeps its distance: {aways:?}"
    );
}
