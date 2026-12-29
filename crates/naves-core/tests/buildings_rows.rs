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
    Entrance, EntranceKind, Front, RowHouse, RowItem, Shape, Space, Stand, front, places, row,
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

    /// A street drawn as `drawn` of which `built` was built: `None` for nothing.
    fn street(
        &mut self,
        way: i64,
        highway: &str,
        drawn: &[Point],
        built: Option<&[Point]>,
    ) -> &mut Self {
        let tags = BTreeMap::from([("highway".to_string(), highway.to_string())]);
        let nodes: Vec<i64> = (0..drawn.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap_or(0))
            .collect();
        self.features.push(Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: Source::Osm,
            kind: classify(&tags).expect("a road"),
            points: drawn.to_vec(),
            nodes,
        });
        self.graph = build_graph(&self.features);
        let main = matches!(highway, "motorway" | "trunk" | "primary" | "secondary");
        if let Some(run) = built {
            self.around.kept.push(kept(
                KeepKind::Road,
                Outline::Strip {
                    line: run.to_vec(),
                    half_m: 3.5,
                },
            ));
            self.around.lines.push(BuiltLine {
                id: format!("osm/way/{way}"),
                kind: LineKind::Road,
                original: drawn.to_vec(),
                built: vec![run.to_vec()],
                half_width_m: 3.5,
                unpaved: false,
                main,
            });
        } else {
            self.around.lines.push(BuiltLine {
                id: format!("osm/way/{way}"),
                kind: LineKind::Road,
                original: drawn.to_vec(),
                built: Vec::new(),
                half_width_m: 3.5,
                unpaved: false,
                main,
            });
        }
        self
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
    assert_eq!(found.iter().filter(|one| one.is_some()).count(), 3);
    for stand in found.iter().flatten() {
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
    let mut order: Vec<f64> = found.iter().flatten().map(|stand| stand.centre.0).collect();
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
    for stand in found.iter().flatten() {
        assert!(
            (away_from(&built, stand.centre) - (3.5 + AWAY_M + 3.0)).abs() < 0.3,
            "35 m of a moved road is still within the search of 40 m"
        );
    }
    assert_eq!(found.iter().filter(|one| one.is_some()).count(), 2);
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
    let aways: Vec<f64> = found.iter().flatten().map(|stand| stand.away_m).collect();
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
    // a curve of 15 m radius, the houses on the inside and on the outside
    let circle = (400.0, 400.0);
    let drawn = arc(circle, 15.0, 180.0, 300.0, 40);
    let mut bed = Bed::new();
    bed.street(1, "residential", &drawn, Some(&drawn));
    let shape = model(10.0, 6.0);
    let space = bed.space();
    let mut fronts: Vec<(bool, Front)> = Vec::new();
    for left in [true, false] {
        fronts.push((left, bed.front(1, left).expect("a front")));
    }
    for (left, front) in &fronts {
        let steps: Vec<f64> = (0..6).map(|i| 2.0 + 3.0 * f64::from(i)).collect();
        let houses: Vec<RowHouse<'_>> = steps
            .iter()
            .map(|&at| house(&shape, at, AWAY_M, 1.0, false))
            .collect();
        let found = row(&houses, front, &space);
        let stands: Vec<&Stand> = found.iter().flatten().collect();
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
        .filter(|(_, one)| one.is_none())
        .map(|(i, _)| i)
        .collect();
    assert!(
        !dropped.is_empty(),
        "five houses of 10 m do not fit into one crowded part"
    );
    for &i in &dropped {
        for (j, one) in found.iter().enumerate() {
            if one.is_some() {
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
                wall: wall(2.0 * halves[i].max(0.0) + 4.0, 6.0),
                worth: 1.0,
                row_house: false,
            })
            .collect();
        let found = row(&houses, &front, &space);
        let stands: Vec<&Stand> = found.iter().flatten().collect();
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
        // the order of reality holds between two houses that stand
        let mut kept: Vec<(usize, f64)> = found
            .iter()
            .enumerate()
            .filter_map(|(i, one)| one.as_ref().map(|stand| (i, stand.at_m)))
            .collect();
        kept.sort_by(|a, b| a.1.total_cmp(&b.1));
        for pair in kept.windows(2) {
            prop_assert!(
                wishes[pair[0].0] <= wishes[pair[1].0] + 1e-9 || pair[0].1 <= pair[1].1,
                "the row keeps the order of the wishes"
            );
        }
        // the same for an input that comes the other way round: the same places, the same houses
        let mut turned: Vec<RowHouse<'_>> = houses.clone();
        turned.reverse();
        let again = row(&turned, &front, &space);
        let mut first: Vec<(f64, f64, f64)> = found
            .iter()
            .flatten()
            .map(|stand| (stand.at_m, stand.away_m, stand.yaw))
            .collect();
        let mut second: Vec<(f64, f64, f64)> = again
            .iter()
            .flatten()
            .map(|stand| (stand.at_m, stand.away_m, stand.yaw))
            .collect();
        first.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        second.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        prop_assert_eq!(first, second, "the order of the input does not matter");
    }
}
