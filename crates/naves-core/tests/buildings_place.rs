// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Room, facing and spreading of buildings (design 6.7), with synthetic models and surroundings.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; failing loudly is the point"
)]

use std::sync::atomic::{AtomicUsize, Ordering};

use naves_core::buildings::{
    Build, BuildingModel, Built, Category, Entrance, EntranceKind, Fate, Ground, GroupItem, Item,
    LEFT_M, MOVE_MAX_LANDMARK_M, MOVE_MAX_M, ModelSet, NearRoad, NoPlace, Obstacle, PalaceSize,
    Part, REACH_M, Seat, Shape, Space, Style, WhyDropped, best_yaw, check, footprint, fronts,
    landmark_fronts, last_resort, palace_places, palace_shape, place_group, spread, stand_ins,
    zero_at,
};
use naves_core::flat::{Point, Rect, overlap_area, push};
use naves_core::heightmap::Heightmap;
use naves_core::stop::Stop;
use naves_core::surround::{BuiltLine, KeepKind, KeptShape, LineKind, Outline, Surroundings};
use rayon::ThreadPoolBuilder;

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{SIDE_M, kept};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

const MAP: f64 = 500.0;
const EAST: Point = (1.0, 0.0);
const NORTH: Point = (0.0, 1.0);
const SOUTH: Point = (0.0, -1.0);
/// What a conflict may still be over its distance.
const SLACK: f64 = 0.3;

fn rect(centre: Point, along: Point, long: f64, short: f64) -> Rect {
    Rect {
        centre,
        along,
        half: (long / 2.0, short / 2.0),
    }
}

fn house_at(x: f64, y: f64) -> Rect {
    rect((x, y), EAST, 10.0, 8.0)
}

fn item(site: usize, wish: Rect, reach_m: f64, worth: f64) -> Item {
    Item {
        site,
        wish,
        reach_m,
        worth,
        row_house: false,
        road: None,
    }
}

fn strip(kind: KeepKind, line: &[Point], half_m: f64) -> KeptShape {
    kept(
        kind,
        Outline::Strip {
            line: line.to_vec(),
            half_m,
        },
    )
}

fn ring(kind: KeepKind, outer: &[Point], holes: Vec<Vec<Point>>) -> KeptShape {
    kept(
        kind,
        Outline::Ring {
            outer: outer.to_vec(),
            holes,
        },
    )
}

/// A road as built: its strip and its line, `main` for a main road.
fn add_road(around: &mut Surroundings, line: &[Point], half_m: f64, main: bool) {
    around.kept.push(strip(KeepKind::Road, line, half_m));
    around.lines.push(BuiltLine {
        id: format!("osm/way/{}", around.lines.len()),
        kind: LineKind::Road,
        original: line.to_vec(),
        built: vec![line.to_vec()],
        half_width_m: half_m,
        unpaved: false,
        main,
    });
}

fn road(line: &[Point], half_m: f64) -> Surroundings {
    let mut around = Surroundings::default();
    add_road(&mut around, line, half_m, false);
    around
}

fn empty() -> Space {
    Space::new(&Surroundings::default(), MAP)
}

fn at(fate: Fate) -> Point {
    match fate {
        Fate::At(p) => p,
        Fate::Dropped(why) => panic!("dropped: {why:?}"),
    }
}

fn moved(item: &Item, to: Point) -> Rect {
    Rect {
        centre: to,
        ..item.wish
    }
}

fn always(_: usize, _: Point) -> bool {
    true
}

/// Whether the space has nothing against the rectangle.
fn open(space: &Space, rect: Rect, row_house: bool) -> bool {
    space.conflicts(&rect, row_house) == Vec::new()
}

fn num(i: usize) -> f64 {
    f64::from(u32::try_from(i).unwrap())
}

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Whether the two rectangles are `gap` apart, but for the slack.
fn apart(a: &Rect, b: &Rect, gap: f64) -> bool {
    push(a, b, gap).is_none_or(|(amount, _)| amount <= SLACK + 1e-9)
}

/// Every pair of the placed ones is apart and the space has nothing against any.
fn assert_clean(items: &[Item], fates: &[Fate], space: &Space) {
    let placed: Vec<(Rect, bool)> = items
        .iter()
        .zip(fates)
        .filter_map(|(item, fate)| match fate {
            Fate::At(p) => Some((moved(item, *p), item.row_house)),
            Fate::Dropped(_) => None,
        })
        .collect();
    for (i, (a, row_a)) in placed.iter().enumerate() {
        let left = space.conflicts(a, *row_a);
        assert!(left.iter().all(|c| c.0 <= SLACK + 1e-9), "{a:?}: {left:?}");
        for (b, row_b) in &placed[i + 1..] {
            let gap = if *row_a && *row_b { 0.0 } else { 4.0 };
            assert!(apart(a, b, gap), "{a:?} and {b:?}");
            assert!(overlap_area(a, b) < 0.01, "{a:?} on {b:?}");
        }
    }
}

#[test]
fn two_houses_on_each_other_move_apart() {
    let items = [
        item(1, house_at(100.0, 100.0), 30.0, 80.0),
        item(2, house_at(100.0, 100.0), 30.0, 80.0),
    ];
    let fates = spread(&items, &empty(), &always);
    let (a, b) = (at(fates[0]), at(fates[1]));
    assert!(distance(a, b) >= 8.0 + 4.0 - SLACK, "{a:?} {b:?}");
    assert_clean(&items, &fates, &empty());
}

#[test]
fn a_house_on_a_road_moves_to_its_side() {
    let around = road(&[(0.0, 50.0), (500.0, 50.0)], 3.5);
    let space = Space::new(&around, MAP);
    for (wish_y, north) in [(51.0, true), (49.0, false)] {
        let items = [item(1, house_at(100.0, wish_y), 30.0, 80.0)];
        let p = at(spread(&items, &space, &always)[0]);
        assert_eq!(p.1 > 50.0, north, "{p:?}");
        let edge = (p.1 - 50.0).abs() - 4.0 - 3.5;
        assert!(edge >= 1.5 - SLACK, "{edge}");
        // a step moves 1.3 times the push, so a little further than needed
        assert!(edge <= 1.5 + 0.3 * 8.0 + SLACK, "{edge}");
    }
}

#[test]
fn a_house_whose_road_is_nowhere_near_keeps_its_place() {
    // it stands at a road in reality and none was built near it: its own place is never too far off, and where that is
    // taken it goes to the nearest other one
    let space = Space::new(&road(&[(0.0, 50.0), (500.0, 50.0)], 3.5), MAP);
    let at_road = |y: f64| Item {
        road: Some(NearRoad {
            wall_m: 6.0,
            most_m: 10.0,
        }),
        ..item(1, house_at(200.0, y), 60.0, 80.0)
    };
    for y in [150.0, 400.0] {
        let p = at(spread(&[at_road(y)], &space, &|_, _| true)[0]);
        assert!(distance(p, (200.0, y)) < 1e-9, "{p:?}");
        let away = |_: usize, p: Point| distance(p, (200.0, y)) > 3.0;
        let p = at(spread(&[at_road(y)], &space, &away)[0]);
        assert!(distance(p, (200.0, y)) < 6.0, "{p:?}");
        // as far as the road is known, no further from it than its own place
        assert!(y > 200.0 || p.1 <= y + 1e-9, "{p:?}");
    }
}

#[test]
fn a_house_at_a_road_keeps_near_it_when_it_has_to_go() {
    // a house 6 m from the middle of a road that may not stand within 14 m of its own place, and not beside the road
    // within 20 m: away from the road there is a place at 14 m, along it at 20 m
    let around = road(&[(0.0, 50.0), (500.0, 50.0)], 3.5);
    let space = Space::new(&around, MAP);
    let wish = house_at(200.0, 60.0);
    let stands = |_: usize, p: Point| {
        distance(p, wish.centre) >= 14.0 && (p.1 > 66.0 || (p.0 - 200.0).abs() >= 20.0)
    };
    let free = item(1, wish, 60.0, 80.0);
    let own = Item {
        road: Some(NearRoad {
            wall_m: 6.0,
            most_m: f64::INFINITY,
        }),
        ..free
    };
    let p = at(spread(&[free], &space, &stands)[0]);
    assert!(distance(p, wish.centre) < 14.5 && p.1 > 66.0, "{p:?}");
    let p = at(spread(&[own], &space, &stands)[0]);
    assert!(
        (19.9..23.0).contains(&(p.0 - 200.0).abs()) && p.1 < 62.0,
        "{p:?}"
    );
    // and where only places too far from every road are left, it has none
    let far = |_: usize, p: Point| p.1 > 75.0;
    let most = Item {
        road: Some(NearRoad {
            wall_m: 6.0,
            most_m: 10.0,
        }),
        ..free
    };
    assert!(matches!(
        spread(&[free], &space, &far)[0],
        Fate::At(p) if p.1 > 75.0
    ));
    assert!(matches!(spread(&[most], &space, &far)[0], Fate::Dropped(_)));
}

#[test]
fn nobody_crosses_a_road() {
    let around = road(&[(0.0, 50.0), (500.0, 50.0)], 3.5);
    let space = Space::new(&around, MAP);
    assert!(space.crosses_road((100.0, 40.0), (100.0, 60.0)));
    assert!(space.crosses_road((500.0, 40.0), (500.0, 60.0)));
    assert!(!space.crosses_road((100.0, 60.0), (100.0, 55.0)));
    // from the line itself either side is open
    assert!(!space.crosses_road((100.0, 50.0), (100.0, 60.0)));
    // a house behind pushes one over the road, but it does not go
    let mut behind = space.clone();
    behind.take(house_at(100.0, 60.0), &[], false);
    let pushed = [item(1, house_at(100.0, 58.0), 30.0, 80.0)];
    let fate = spread(&pushed, &behind, &always)[0];
    assert!(!matches!(fate, Fate::At(p) if p.1 < 50.0), "{fate:?}");
    // and no place over the road is one, though it is the only one where it would stand
    let south = |_, p: Point| p.1 < 50.0;
    assert_eq!(
        spread(
            &[item(1, house_at(100.0, 59.0), 30.0, 80.0)],
            &space,
            &south
        ),
        [Fate::Dropped(WhyDropped::NoStanding)]
    );
    // eight houses on one place just north of the road push each other towards it
    let items: Vec<Item> = (0..8)
        .map(|i| item(i, house_at(100.0 + num(i) * 0.1, 61.0), 30.0, 80.0))
        .collect();
    let fates = spread(&items, &space, &always);
    for fate in &fates {
        if let Fate::At(p) = fate {
            assert!(p.1 > 50.0, "{p:?}");
        }
    }
    // they stack away from the road, which only one column of 30 m holds
    assert!(fates.iter().filter(|f| matches!(f, Fate::At(_))).count() >= 3);
    assert_clean(&items, &fates, &space);
}

#[test]
fn nobody_moves_over_30_m() {
    let items: Vec<Item> = (0..40)
        .map(|i| item(i, house_at(200.0 + num(i) * 0.01, 200.0), 30.0, 80.0))
        .collect();
    let fates = spread(&items, &empty(), &always);
    let mut placed = 0;
    for (item, fate) in items.iter().zip(&fates) {
        if let Fate::At(p) = fate {
            placed += 1;
            assert!(distance(*p, item.wish.centre) <= 30.0 + 1e-9, "{p:?}");
        }
    }
    assert!(placed > 5 && placed < 40, "{placed}");
    assert_clean(&items, &fates, &empty());
}

#[test]
fn the_shed_goes_before_the_house() {
    let house = item(2, house_at(100.0, 100.0), 0.5, 80.0);
    let shed = item(1, rect((101.0, 100.0), EAST, 5.0, 4.0), 0.5, 20.0);
    for items in [[house, shed], [shed, house]] {
        let fates = spread(&items, &empty(), &always);
        for (item, fate) in items.iter().zip(&fates) {
            match fate {
                Fate::At(_) => assert_eq!(item.site, 2),
                Fate::Dropped(why) => {
                    assert_eq!((item.site, *why), (1, WhyDropped::NoRoom));
                }
            }
        }
    }
}

#[test]
fn a_farm_at_1_to_2_keeps_its_five_buildings() {
    // the places of a real farm, halved, with the buildings at full size
    let items = [
        item(1, house_at(100.0, 100.0), 30.0, 240.0),
        item(2, rect((110.0, 102.0), NORTH, 16.0, 9.0), 30.0, 144.0),
        item(3, rect((98.0, 112.0), EAST, 14.0, 8.0), 30.0, 112.0),
        item(4, rect((106.0, 110.0), EAST, 6.0, 5.0), 30.0, 30.0),
        item(5, rect((92.0, 96.0), EAST, 7.0, 5.0), 30.0, 35.0),
    ];
    let fates = spread(&items, &empty(), &always);
    assert_eq!(
        fates.iter().filter(|f| matches!(f, Fate::At(_))).count(),
        5,
        "{fates:?}"
    );
    assert_clean(&items, &fates, &empty());
}

#[test]
fn a_house_pushed_over_the_edge_of_the_map_comes_back_or_goes() {
    let space = Space::new(&Surroundings::default(), 200.0);
    let items = [
        item(1, house_at(-2.0, 100.0), 30.0, 80.0),
        item(2, house_at(100.0, 199.0), 30.0, 80.0),
        item(3, house_at(-60.0, 100.0), 30.0, 80.0),
    ];
    let fates = spread(&items, &space, &always);
    for i in [0, 1] {
        let p = at(fates[i]);
        let r = moved(&items[i], p);
        for c in r.corners() {
            assert!(
                (-SLACK..=200.0 + SLACK).contains(&c.0) && (-SLACK..=200.0 + SLACK).contains(&c.1),
                "{c:?}"
            );
        }
    }
    assert_eq!(fates[2], Fate::Dropped(WhyDropped::NoRoom));
}

#[test]
fn a_house_keeps_3_m_from_water_and_6_from_a_rail_bed() {
    for (kind, gap, why) in [
        (KeepKind::WaterBank, 3.0, Obstacle::Water),
        (KeepKind::RailBed, 6.0, Obstacle::RailBed),
    ] {
        let mut around = Surroundings::default();
        around
            .kept
            .push(strip(kind, &[(0.0, 50.0), (500.0, 50.0)], 1.0));
        let space = Space::new(&around, MAP);
        // the edge of the strip is at y = 51, the house's side at y - 4
        let at_gap = |d: f64| house_at(100.0, 51.0 + d + 4.0);
        assert!(open(&space, at_gap(gap + 0.01), false));
        let near = space.conflicts(&at_gap(gap - 1.0), false);
        assert_eq!(near.len(), 1, "{near:?}");
        assert!((near[0].0 - 1.0).abs() < 1e-6, "{near:?}");
        assert!(near[0].1.1 > 0.99, "away from the strip: {near:?}");
        assert!(space.blockers(&at_gap(gap - 1.0), false).contains(&why));
        let items = [item(1, house_at(100.0, 55.0), 30.0, 80.0)];
        let p = at(spread(&items, &space, &always)[0]);
        assert!(p.1 - 4.0 - 51.0 >= gap - SLACK, "{p:?}");
    }
}

#[test]
fn a_main_road_keeps_3_m_and_a_small_one_1_5() {
    let mut around = Surroundings::default();
    add_road(&mut around, &[(0.0, 50.0), (500.0, 50.0)], 4.5, true);
    add_road(&mut around, &[(0.0, 150.0), (500.0, 150.0)], 3.5, false);
    // a side road that ends in the main one is small up to its end
    add_road(&mut around, &[(300.0, 50.0), (300.0, 100.0)], 3.0, false);
    let space = Space::new(&around, MAP);
    // wall to edge: main 3 m, small 1.5 m
    assert!(open(&space, house_at(100.0, 54.5 + 3.01 + 4.0), false));
    assert!(!open(&space, house_at(100.0, 54.5 + 2.9 + 4.0), false));
    assert!(open(&space, house_at(100.0, 153.5 + 1.51 + 4.0), false));
    assert!(!open(&space, house_at(100.0, 153.5 + 1.4 + 4.0), false));
    assert!(open(&space, house_at(303.0 + 1.51 + 5.0, 90.0), false));
    assert!(!open(&space, house_at(303.0 + 1.4 + 5.0, 90.0), false));
}

#[test]
fn lots_water_areas_placed_models_and_decks_are_obstacles() {
    let square = |x: f64, y: f64, s: f64| vec![(x, y), (x + s, y), (x + s, y + s), (x, y + s)];
    let mut around = Surroundings::default();
    around
        .kept
        .push(ring(KeepKind::Lot, &square(0.0, 0.0, 40.0), Vec::new()));
    around.kept.push(ring(
        KeepKind::WaterBank,
        &square(100.0, 0.0, 80.0),
        vec![square(120.0, 20.0, 40.0)],
    ));
    around.kept.push(ring(
        KeepKind::PlacedModel,
        &square(200.0, 0.0, 6.0),
        Vec::new(),
    ));
    around
        .kept
        .push(ring(KeepKind::Deck, &square(230.0, 0.0, 6.0), Vec::new()));
    // no obstacle: the outlines of OpenStreetMap, paths, power lines
    around.kept.push(ring(
        KeepKind::Building,
        &square(300.0, 0.0, 20.0),
        Vec::new(),
    ));
    around.kept.push(strip(
        KeepKind::Path,
        &[(300.0, 100.0), (400.0, 100.0)],
        1.0,
    ));
    let space = Space::new(&around, MAP);
    // a lot: 1 m, and deep inside it is pushed all the way out
    assert!(open(&space, house_at(20.0, 45.01), false));
    assert!(!open(&space, house_at(20.0, 44.9), false));
    let inside = space.conflicts(&house_at(20.0, 35.0), false);
    assert!((inside[0].0 - 10.0).abs() < 1e-6, "{inside:?}");
    assert!(inside[0].1.1 > 0.99, "{inside:?}");
    // the water area: 3 m, the island in it is land
    assert!(open(&space, house_at(140.0, 40.0), false));
    assert!(!open(&space, house_at(140.0, 53.5), false));
    assert!(!open(&space, house_at(110.0, 40.0), false));
    // a placed model 1 m, a deck as a small road
    assert!(open(&space, house_at(203.0, 11.01), false));
    assert!(!open(&space, house_at(203.0, 10.9), false));
    assert!(open(&space, house_at(233.0, 11.51), false));
    assert!(!open(&space, house_at(233.0, 11.4), false));
    assert!(open(&space, house_at(310.0, 10.0), false));
    assert!(open(&space, house_at(350.0, 100.0), false));
}

#[test]
fn what_is_taken_is_kept_free_and_row_houses_touch() {
    let mut space = empty();
    let front = rect((200.0, 93.0), NORTH, 2.0, 1.0);
    space.take(house_at(100.0, 100.0), &[], false);
    space.take(house_at(200.0, 100.0), &[front], true);
    assert!(!open(&space, house_at(113.9, 100.0), false));
    assert!(open(&space, house_at(114.01, 100.0), false));
    assert!(open(&space, house_at(210.01, 100.0), true));
    assert!(!open(&space, house_at(209.0, 100.0), true));
    assert!(!open(&space, house_at(210.01, 100.0), false));
    // the ground in front of a door is taken without a distance, also from a row house
    let on_front = house_at(200.0, 89.0);
    let found = space.conflicts(&on_front, true);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        space
            .blockers(&on_front, true)
            .contains(&Obstacle::Entrance)
    );
    assert!(open(&space, house_at(200.0, 87.9), true));
    let mut row = item(1, on_front, 30.0, 10.0);
    row.row_house = true;
    let p = at(spread(&[row], &space, &always)[0]);
    assert!(apart(&moved(&row, p), &front, 0.0), "{p:?}");
}

#[test]
fn a_dropped_house_takes_the_free_place_beside_it() {
    // two lots 6 m apart hold no 10 m house between them, so it is pressed by both and goes; beyond the end of the
    // lots, 8 m north, there is a place
    let square =
        |x: f64, y: f64, w: f64, h: f64| vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    let mut around = Surroundings::default();
    around.kept.push(ring(
        KeepKind::Lot,
        &square(80.0, 80.0, 17.0, 12.0),
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &square(103.0, 80.0, 17.0, 12.0),
        Vec::new(),
    ));
    let space = Space::new(&around, MAP);
    let items = [item(1, house_at(100.0, 90.0), 30.0, 80.0)];
    let fates = spread(&items, &space, &always);
    let p = at(fates[0]);
    assert!(distance(p, (100.0, 98.0)) < 1e-6, "{p:?}");
    assert_clean(&items, &fates, &space);
}

#[test]
fn a_house_pushed_too_far_comes_back() {
    // the shed cannot get out of the road (it may move 0.3 m) and pushes the house north before it goes; the house
    // then comes back to its wish, which is free again
    let around = road(&[(0.0, 100.0), (500.0, 100.0)], 1.5);
    let space = Space::new(&around, MAP);
    let items = [
        item(1, house_at(100.0, 108.0), 30.0, 240.0),
        item(2, rect((100.0, 102.0), EAST, 5.0, 4.0), 0.3, 20.0),
    ];
    let fates = spread(&items, &space, &always);
    assert_eq!(
        fates[1],
        Fate::Dropped(WhyDropped::NoRoom),
        "{:?}",
        fates[1]
    );
    let p = at(fates[0]);
    let off = distance(p, items[0].wish.centre);
    assert!(off < 0.01, "{p:?}, {off} m from the wish");
    assert_clean(&items, &fates, &space);
}

#[test]
fn a_house_on_a_cliff_finds_the_ledge() {
    // one thread: how many places after the first good one are asked too depends on the threads
    let pool = ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let items = [item(7, house_at(100.0, 100.0), 30.0, 80.0)];
    let calls = AtomicUsize::new(0);
    // only a ledge 12 to 20 m east of the wish holds a house
    let ledge = |site: usize, p: Point| {
        calls.fetch_add(1, Ordering::Relaxed);
        assert_eq!(site, 0, "the index of the item");
        (112.0..=120.0).contains(&p.0) && (96.0..=104.0).contains(&p.1)
    };
    let p = at(pool.install(|| spread(&items, &empty(), &ledge))[0]);
    assert!((112.0..=120.0).contains(&p.0), "{p:?}");
    // the nearest place of the rings to the wish
    assert!(distance(p, (100.0, 100.0)) < 12.5, "{p:?}");
    // there, and the 5 rings nearer again in the pull back, which keeps it where it is
    let asked = calls.load(Ordering::Relaxed);
    assert!(asked < 200, "{asked} calls");

    let calls = AtomicUsize::new(0);
    let nowhere = |_, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        false
    };
    assert_eq!(
        pool.install(|| spread(&items, &empty(), &nowhere)),
        [Fate::Dropped(WhyDropped::NoStanding)]
    );
    // the wish and each place of the 15 rings, once in settle and once more in again
    let asked = calls.load(Ordering::Relaxed);
    assert!(asked <= 2 * (1 + 15 * 16), "{asked} calls");
}

#[test]
fn a_house_that_stands_is_asked_once() {
    let calls = AtomicUsize::new(0);
    let items: Vec<Item> = (0..5)
        .map(|i| item(i, house_at(50.0 + 40.0 * num(i), 100.0), 30.0, 80.0))
        .collect();
    let _ = spread(&items, &empty(), &|_, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        true
    });
    assert_eq!(calls.load(Ordering::Relaxed), 5);
}

#[test]
fn the_result_does_not_depend_on_the_order() {
    let around = road(&[(0.0, 100.0), (500.0, 130.0)], 3.5);
    let space = Space::new(&around, MAP);
    let items: Vec<Item> = (0..30)
        .map(|i| {
            let f = num(i);
            let wish = rect(
                (100.0 + 7.0 * (f % 6.0), 80.0 + 9.0 * (f / 6.0).floor()),
                (1.0, f * 0.1),
                6.0 + f % 5.0,
                5.0,
            );
            // two share a site
            item(i / 2, wish, 30.0, 30.0 + f % 3.0)
        })
        .collect();
    let stands = |_: usize, p: Point| p.0 < 140.0 || p.0 > 142.0;
    let fates = spread(&items, &space, &stands);
    let order: Vec<usize> = (0..30).map(|i| (i * 17 + 5) % 30).collect();
    let shuffled: Vec<Item> = order.iter().map(|&i| items[i]).collect();
    let again = spread(&shuffled, &space, &stands);
    for (&from, fate) in order.iter().zip(&again) {
        assert_eq!(*fate, fates[from], "item {from}");
    }
}

#[test]
fn odd_input_does_no_harm() {
    let mut around = road(&[(50.0, 50.0)], 3.0);
    around.kept.push(strip(KeepKind::Road, &[], 3.0));
    around.kept.push(strip(
        KeepKind::WaterBank,
        &[(f64::NAN, 1.0), (2.0, 1.0)],
        3.0,
    ));
    around
        .kept
        .push(ring(KeepKind::Lot, &[(1.0, 1.0), (2.0, 2.0)], Vec::new()));
    around.kept.push(ring(KeepKind::Lot, &[], Vec::new()));
    add_road(&mut around, &[(10.0, 10.0), (10.0, 10.0)], 3.0, true);
    let mut space = Space::new(&around, MAP);
    space.take(rect((f64::NAN, 1.0), EAST, 5.0, 5.0), &[], false);
    space.take(rect((1e300, 1.0), EAST, 5.0, 5.0), &[], false);
    assert!(!space.crosses_road((f64::NAN, 0.0), (1.0, 1.0)));
    assert!(open(&space, rect((f64::NAN, 1.0), EAST, 5.0, 5.0), false));
    let items = [
        item(1, rect((f64::NAN, 100.0), EAST, 10.0, 8.0), 30.0, 80.0),
        item(2, rect((100.0, 100.0), EAST, 0.0, 0.0), 30.0, 0.0),
        item(3, rect((-1e6, 100.0), EAST, 10.0, 8.0), 30.0, 80.0),
        item(4, house_at(200.0, 100.0), f64::NAN, f64::NAN),
        item(
            5,
            rect((300.0, 100.0), (0.0, 0.0), 10.0, 8.0),
            f64::INFINITY,
            80.0,
        ),
    ];
    let fates = spread(&items, &space, &always);
    assert_eq!(fates.len(), 5);
    assert_eq!(fates[0], Fate::Dropped(WhyDropped::NoRoom));
    assert_eq!(fates[2], Fate::Dropped(WhyDropped::NoRoom));
    assert_eq!(spread(&[], &space, &always), []);
    for (item, fate) in items.iter().zip(&fates) {
        if let Fate::At(p) = fate {
            assert!(p.0.is_finite() && p.1.is_finite(), "{item:?} {p:?}");
        }
    }
}

// --- facing

fn door(at: Point, dir: Point) -> Entrance {
    Entrance {
        at,
        dir,
        width: 1.2,
        sill: 0.1,
        stairs: false,
        kind: EntranceKind::Door,
    }
}

/// A shape of `x` by `z` metres whose rectangle lies off the model's zero.
fn shape(x: f64, z: f64, entrances: Vec<Entrance>) -> Shape {
    let rect = Rect {
        centre: (0.0, 0.0),
        along: if x >= z { EAST } else { NORTH },
        half: (x.max(z) / 2.0, x.min(z) / 2.0),
    };
    Shape {
        rect,
        outline: rect.corners().to_vec(),
        height: 5.0,
        depth: 1.0,
        floor: None,
        entrances,
        enterable: true,
    }
}

/// The way out of the entrance `i`, on the map.
fn out(shape: &Shape, yaw: f64, i: usize) -> Point {
    let d = shape.entrances[i].dir;
    let (sin, cos) = yaw.sin_cos();
    (d.0 * cos + d.1 * sin, d.1 * cos - d.0 * sin)
}

/// The wall of a real building of `long` by `short` metres whose long side runs `along`.
fn wall(along: Point, long: f64, short: f64) -> Rect {
    rect((0.0, 0.0), along, long, short)
}

fn faces(a: Point, b: Point) -> bool {
    a.0 * b.0 + a.1 * b.1 > 0.999
}

#[test]
fn a_footprint_is_the_shape_turned_to_its_place() {
    let mut s = shape(10.0, 8.0, Vec::new());
    s.rect.centre = (20.0, 3.0);
    for yaw in [0.0, 1.0, std::f64::consts::PI] {
        let f = footprint(&s, (100.0, 100.0), yaw);
        assert_eq!(f.centre, (100.0, 100.0));
        assert_eq!(f.half, s.rect.half);
        let zero = zero_at(&s, (100.0, 100.0), yaw);
        // the middle of the model's rectangle, seen from the zero, is the place
        let (sin, cos) = yaw.sin_cos();
        let back = (
            zero.0 + 20.0 * cos + 3.0 * sin,
            zero.1 + 3.0 * cos - 20.0 * sin,
        );
        assert!(distance(back, (100.0, 100.0)) < 1e-9, "{back:?}");
    }
}

#[test]
fn the_door_faces_the_road_not_the_back() {
    let s = shape(10.0, 8.0, vec![door((0.0, -4.0), SOUTH)]);
    let space = empty();
    for road in [NORTH, EAST, SOUTH, (-1.0, 0.0)] {
        // the real one is long along the road
        let yaw = best_yaw(
            &s,
            (100.0, 100.0),
            &wall((road.1, -road.0), 10.0, 8.0),
            Some(road),
            None,
            &space,
        );
        assert!(faces(out(&s, yaw, 0), road), "{road:?} {yaw}");
    }
}

#[test]
fn a_long_barn_keeps_its_direction() {
    // the door is on the short end; the road is to the east, the barn is long north to south
    let s = shape(20.0, 8.0, vec![door((10.0, 0.0), EAST)]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(NORTH, 24.0, 10.0),
        Some(EAST),
        None,
        &empty(),
    );
    let f = footprint(&s, (100.0, 100.0), yaw);
    assert!(f.along.1.abs() > 0.999, "{f:?}");
    // walls at both ends do not turn it across
    let mut walled = empty();
    walled.take(house_at(100.0, 115.0), &[], false);
    walled.take(house_at(100.0, 85.0), &[], false);
    let ends = shape(20.0, 8.0, vec![door((10.0, 0.0), EAST)]);
    let across = best_yaw(
        &ends,
        (100.0, 100.0),
        &wall(NORTH, 24.0, 10.0),
        Some(EAST),
        None,
        &walled,
    );
    assert!(footprint(&ends, (100.0, 100.0), across).along.1.abs() > 0.999);
    // a nearly square real one leaves all four ways: now the door faces the road
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(NORTH, 10.0, 9.5),
        Some(EAST),
        None,
        &empty(),
    );
    assert!(faces(out(&s, yaw, 0), EAST), "{yaw}");
    // a nearly square model takes the real direction where it can
    let s = shape(10.0, 9.5, vec![door((5.0, 0.0), EAST)]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(NORTH, 24.0, 10.0),
        None,
        None,
        &empty(),
    );
    assert!(footprint(&s, (100.0, 100.0), yaw).along.1.abs() > 0.999);
}

#[test]
fn an_entrance_is_not_put_against_a_wall() {
    let s = shape(10.0, 8.0, vec![door((0.0, 4.0), NORTH)]);
    let mut space = empty();
    // a house stands 1 m north of where this one will
    space.take(house_at(100.0, 113.0 - 4.0), &[], false);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        None,
        None,
        &space,
    );
    assert!(faces(out(&s, yaw, 0), SOUTH), "{yaw}");
}

#[test]
fn an_upper_door_does_not_turn_the_house() {
    let mut upper = door((0.0, 4.0), NORTH);
    upper.sill = 3.0;
    upper.width = 3.0;
    let s = shape(10.0, 8.0, vec![upper, door((0.0, -4.0), SOUTH)]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(NORTH),
        None,
        &empty(),
    );
    assert!(
        faces(out(&s, yaw, 0), SOUTH),
        "the lower door faces north: {yaw}"
    );
    assert_eq!(fronts(&s, (100.0, 100.0), yaw).len(), 1);
}

#[test]
fn an_open_side_is_no_door() {
    let mut open = door((0.0, 4.0), NORTH);
    open.kind = EntranceKind::Opening;
    open.width = 8.0;
    let s = shape(10.0, 8.0, vec![open.clone(), door((0.0, -4.0), SOUTH)]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(NORTH),
        None,
        &empty(),
    );
    assert!(
        faces(out(&s, yaw, 1), NORTH),
        "the door, not the open side: {yaw}"
    );
    // a wall before the open side does not count against the door's way
    let mut walled = empty();
    walled.take(house_at(100.0, 91.0), &[], false);
    let turned = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        None,
        None,
        &walled,
    );
    assert!(faces(out(&s, turned, 1), NORTH), "{turned}");
    // of an open side 2 m in front of its middle 3 m are kept
    let kept = fronts(&s, (100.0, 100.0), yaw);
    assert_eq!(kept.len(), 2);
    assert!((kept[0].half.1 - 1.5).abs() < 1e-9 && (kept[0].half.0 - 1.0).abs() < 1e-9);
    // alone it counts
    let s = shape(10.0, 8.0, vec![open]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(NORTH),
        None,
        &empty(),
    );
    assert!(faces(out(&s, yaw, 0), NORTH), "{yaw}");
}

#[test]
fn on_a_farm_the_door_faces_the_yard() {
    let s = shape(10.0, 8.0, vec![door((0.0, -4.0), SOUTH)]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(NORTH),
        Some(SOUTH),
        &empty(),
    );
    assert!(faces(out(&s, yaw, 0), SOUTH), "{yaw}");
}

#[test]
fn the_widest_door_is_the_main_one() {
    let mut wide = door((0.0, 4.0), NORTH);
    wide.width = 2.0;
    let s = shape(10.0, 8.0, vec![door((0.0, -4.0), SOUTH), wide]);
    let yaw = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(SOUTH),
        None,
        &empty(),
    );
    assert!(faces(out(&s, yaw, 1), SOUTH), "{yaw}");
}

#[test]
fn of_equal_ways_the_one_with_a_door_nearest_the_road_wins() {
    // two equal doors at the two ends: neither way is better but by the nearer door
    let s = shape(
        10.0,
        8.0,
        vec![door((2.0, 4.0), NORTH), door((-5.0, 0.0), (-1.0, 0.0))],
    );
    let a = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(NORTH),
        None,
        &empty(),
    );
    let b = best_yaw(
        &s,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        Some(NORTH),
        None,
        &empty(),
    );
    assert_eq!(a.to_bits(), b.to_bits());
    // without entrances the smallest yaw
    let bare = shape(10.0, 8.0, Vec::new());
    let yaw = best_yaw(
        &bare,
        (100.0, 100.0),
        &wall(EAST, 10.0, 8.0),
        None,
        None,
        &empty(),
    );
    assert!(yaw.abs() < 1e-9, "{yaw}");
    // and values that are no numbers give a yaw that is one
    let yaw = best_yaw(
        &s,
        (f64::NAN, 0.0),
        &wall((0.0, 0.0), f64::NAN, 0.0),
        Some((0.0, 0.0)),
        None,
        &empty(),
    );
    assert!(yaw.is_finite());
}

fn palace_model(path: &str, x: f64, z: f64, entrances: Vec<Entrance>) -> BuildingModel {
    BuildingModel {
        path: path.to_string(),
        shape: shape(x, z, entrances),
        category: Category::House,
        style: Style::Any,
        weight: 1.0,
        storeys: 2,
        palace: Some(PalaceSize::Big),
        set: None,
        places: Vec::new(),
        climate: None,
        purpose: None,
        usage: Vec::new(),
        loot: false,
        archive: "test.pbo".to_string(),
    }
}

#[test]
fn a_palace_is_one_building_without_the_doors_between_its_parts() {
    // a door at each end and one to the front, which is -z
    let model = palace_model(
        "a.p3d",
        12.0,
        10.0,
        vec![
            door((-6.0, 0.0), (-1.0, 0.0)),
            door((6.0, 0.0), EAST),
            door((0.0, -5.0), SOUTH),
        ],
    );
    let parts = [
        Part {
            model: &model,
            along: -6.0,
            across: 0.0,
            yaw: 0.0,
        },
        Part {
            model: &model,
            along: 6.0,
            across: 0.0,
            yaw: 0.0,
        },
    ];
    let whole = palace_shape(&parts).unwrap();
    assert_eq!(whole.rect.half, (12.0, 5.0));
    assert_eq!(whole.entrances.len(), 4, "{:?}", whole.entrances);
    assert!(palace_shape(&[]).is_none());
    let yaw = best_yaw(
        &whole,
        (100.0, 100.0),
        &wall(EAST, 24.0, 10.0),
        Some(NORTH),
        None,
        &empty(),
    );
    let places = palace_places(&parts, (100.0, 100.0), yaw);
    // turned as a whole: the parts still touch, and both fronts are to the north
    assert!((distance(places[0].0, places[1].0) - 12.0).abs() < 1e-9);
    for (zero, part_yaw) in places {
        let front = fronts(&model.shape, zero, part_yaw);
        assert!(front[2].centre.1 > 105.0, "{front:?}");
    }
}

// --- property

prop_compose! {
    fn any_item()(x in 40.0..160.0_f64, y in 40.0..160.0_f64, turn in 0.0..3.2_f64,
                  long in 3.0..18.0_f64, short in 3.0..9.0_f64, reach in 0.0..30.0_f64,
                  worth in 1.0..400.0_f64, row in proptest::bool::weighted(0.2)) -> Item {
        Item {
            site: 0,
            wish: rect((x, y), (turn.cos(), turn.sin()), long.max(short), short),
            reach_m: reach,
            worth,
            row_house: row,
            road: None,
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(20_261_227),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/buildings-place.txt",
        ))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn no_overlap_is_left(
        mut items in prop::collection::vec(any_item(), 1..40),
        roads in prop::collection::vec(
            ((0.0..200.0_f64, 0.0..200.0_f64), (0.0..200.0_f64, 0.0..200.0_f64), 2.0..5.0_f64, any::<bool>()),
            0..4),
    ) {
        for (i, item) in items.iter_mut().enumerate() {
            item.site = i;
        }
        let mut around = Surroundings::default();
        for (a, b, half, main) in roads {
            add_road(&mut around, &[a, b], half, main);
        }
        let space = Space::new(&around, 200.0);
        let fates = spread(&items, &space, &always);
        assert_clean(&items, &fates, &space);
        for (item, fate) in items.iter().zip(&fates) {
            if let Fate::At(p) = fate {
                prop_assert!(distance(*p, item.wish.centre) <= item.reach_m + 1e-9);
                prop_assert!(!space.crosses_road(item.wish.centre, *p));
            }
        }
    }
}

// ---- a group on the real ground (part 4) ----

fn free_ground(hm: &Heightmap) -> Vec<bool> {
    vec![false; hm.h.len()]
}

/// A house of `long` x `short` m with a floor, `path` for its file.
fn house_model(path: &str, long: f64, short: f64, height: f64) -> BuildingModel {
    let (a, b) = (long / 2.0, short / 2.0);
    BuildingModel {
        path: path.to_string(),
        shape: Shape {
            rect: Rect {
                centre: (0.0, 0.0),
                along: EAST,
                half: (a, b),
            },
            outline: vec![(-a, -b), (a, -b), (a, b), (-a, b)],
            height,
            depth: 1.8,
            floor: Some(0.6),
            entrances: Vec::new(),
            enterable: true,
        },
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

/// One building of a group: the house `model` at `wish`, not turned, on its own.
fn group_item(
    site: usize,
    wish: Rect,
    model: &BuildingModel,
    reach: f64,
    worth: f64,
) -> GroupItem<'_> {
    GroupItem {
        item: item(site, wish, reach, worth),
        wall: wish,
        road: None,
        yard: None,
        built: Built::Model(model),
        max_move_m: MOVE_MAX_M,
        landmark: false,
        look: None,
        yaw: 0.0,
        behind: None,
    }
}

/// Where a build stands, if it stands.
fn stood(build: &Build<'_>) -> Option<(Point, f64)> {
    match build {
        Build::Stands { centre, yaw, .. } => Some((*centre, *yaw)),
        Build::Dropped(_) => None,
    }
}

#[test]
fn neighbours_on_a_slope_do_not_lose_each_other() {
    // 16 m cells and a slope to the north: what one house takes of the ground is what the other one needs
    let hm = buildings::terrain(SIDE_M, 16.0, |_, y| 0.25 * y);
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let items = [
        group_item(1, house_at(100.0, 100.0), &models[0], 30.0, 80.0),
        group_item(2, house_at(100.0, 114.0), &models[0], 30.0, 80.0),
    ];
    // as it was done before: spread the group on the ground before it, then seat the buildings one after the other
    // and lose the one whose ground a neighbour has taken
    let mut space = empty();
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let before = ground.clone();
    let wishes: Vec<Item> = items.iter().map(|g| g.item).collect();
    let fates = spread(&wishes, &space, &|n, p| match items.get(n) {
        Some(g) => before.seat(&g.built.placed(p, g.yaw), g.max_move_m).is_ok(),
        None => false,
    });
    let mut lost = 0;
    for (g, fate) in items.iter().zip(&fates) {
        let Fate::At(p) = *fate else {
            lost += 1;
            continue;
        };
        let Ok(height) = ground.seat(&g.built.placed(p, g.yaw), g.max_move_m) else {
            lost += 1;
            continue;
        };
        let shape = g.built.shape().unwrap();
        space.take(
            footprint(&shape, p, g.yaw),
            &fronts(&shape, p, g.yaw),
            g.item.row_house,
        );
        ground.take(&height);
    }
    assert_eq!(lost, 1, "the second house of the two should be lost");
    // the group places both, each on the ground as the ones before it left it
    let mut space = empty();
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let built = place_group(&items, &mut space, &mut ground, &set);
    let mut placed: Vec<Rect> = Vec::new();
    for (i, build) in built.iter().enumerate() {
        let (p, yaw) = stood(build).unwrap_or_else(|| panic!("{i} lost: {build:?}"));
        assert!(
            distance(p, items[i].item.wish.centre) <= items[i].item.reach_m + 1e-9,
            "{i}: {p:?}"
        );
        let shape = items[i].built.shape().unwrap();
        let rect = footprint(&shape, p, yaw);
        for other in &placed {
            assert!(
                overlap_area(&rect, other) < 0.01,
                "{i}: {rect:?} on {other:?}"
            );
        }
        placed.push(rect);
    }
    assert_eq!(placed.len(), 2);
}

#[test]
fn a_house_that_fits_nowhere_gets_a_lower_model() {
    // two lots 11 m apart hold no 10 m house, and its reach keeps it between them; the 8 m one fits
    let square =
        |x: f64, y: f64, w: f64, h: f64| vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    let mut around = Surroundings::default();
    around.kept.push(ring(
        KeepKind::Lot,
        &square(80.0, 80.0, 15.0, 40.0),
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &square(106.0, 80.0, 15.0, 40.0),
        Vec::new(),
    ));
    let mut space = Space::new(&around, MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [
        house_model("a.p3d", 10.0, 8.0, 6.0),
        house_model("b.p3d", 8.0, 6.0, 4.0),
    ];
    let set = ModelSet::new(&models);
    let items = [group_item(1, house_at(100.5, 100.0), &models[0], 1.0, 80.0)];
    let built = place_group(&items, &mut space, &mut ground, &set);
    let Some((p, _)) = stood(&built[0]) else {
        panic!("lost: {:?}", built[0]);
    };
    assert!(distance(p, items[0].item.wish.centre) < 1.0, "{p:?}");
    match &built[0] {
        Build::Stands { standing, .. } => assert_eq!(standing.path(), "b.p3d"),
        Build::Dropped(_) => panic!("dropped"),
    }
}

// ---- a landmark across a road (design 6.7, rule 3, the exception) ----

/// A road across the map at y = 50 with a lot over its whole north side within 60 m of (100, 59.5): a building there
/// has no place of its own, the south side is open.
fn north_side_is_a_lot() -> Surroundings {
    let mut around = road(&[(0.0, 50.0), (500.0, 50.0)], 3.5);
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 53.5), (200.0, 53.5), (200.0, 140.0), (0.0, 140.0)],
        Vec::new(),
    ));
    around
}

/// A road at y = 50, a lot over its north side, and south of the road a lot everywhere but a pocket 8 m wide and 14 m
/// deep that holds one building of 8 m and nothing else.
fn a_pocket_south_of_a_road() -> Surroundings {
    let mut around = north_side_is_a_lot();
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 0.0), (256.0, 0.0), (256.0, 30.0), (0.0, 30.0)],
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 30.0), (95.0, 30.0), (95.0, 46.5), (0.0, 46.5)],
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &[(105.0, 30.0), (256.0, 30.0), (256.0, 46.5), (105.0, 46.5)],
        Vec::new(),
    ));
    around
}

/// The same building as a landmark: the most worth, the reach and the ground of one.
fn as_landmark(mut g: GroupItem<'_>) -> GroupItem<'_> {
    g.landmark = true;
    g.item.worth = 1.0e6;
    g.item.reach_m = REACH_M;
    g.max_move_m = MOVE_MAX_LANDMARK_M;
    g
}

#[test]
fn a_landmark_crosses_a_road_when_its_own_side_has_no_place() {
    let around = north_side_is_a_lot();
    let before = Space::new(&around, MAP);
    assert!(before.crosses_road((100.0, 59.5), (100.0, 39.5)));
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let items = [as_landmark(group_item(
        1,
        house_at(100.0, 59.5),
        &models[0],
        0.0,
        0.0,
    ))];
    let mut space = before.clone();
    let built = place_group(&items, &mut space, &mut ground, &set);
    let Some((p, yaw)) = stood(&built[0]) else {
        panic!("the landmark stands nowhere: {:?}", built[0]);
    };
    let rect = footprint(&items[0].built.shape().unwrap(), p, yaw);
    // on the other side of the road
    assert!(p.1 < 50.0, "{p:?}");
    // off the road and its keep, but for what the placement may leave itself
    assert!(
        rect.centre.1 + rect.half.1 <= 46.5 - 1.5 + LEFT_M + 1e-9,
        "{rect:?} is on the road"
    );
    // within its reach, and where nothing else is
    assert!(
        distance(p, items[0].item.wish.centre) <= REACH_M + 1e-9,
        "{p:?} is further than the reach: the ground is not free on its own side"
    );
    assert!(
        before
            .conflicts(&rect, false)
            .iter()
            .all(|(amount, _)| *amount <= LEFT_M + 1e-9),
        "{rect:?} is not free"
    );
}

#[test]
fn a_landmark_stays_on_its_side_when_a_lower_model_fits_there() {
    // the north side is free up to y = 62 and a lot takes the rest: only a model 6 m deep or less fits there
    let mut around = road(&[(0.0, 50.0), (500.0, 50.0)], 3.5);
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 62.0), (200.0, 62.0), (200.0, 140.0), (0.0, 140.0)],
        Vec::new(),
    ));
    let before = Space::new(&around, MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [
        house_model("a.p3d", 10.0, 12.0, 6.0),
        house_model("b.p3d", 8.0, 5.0, 4.0),
    ];
    let set = ModelSet::new(&models);
    let items = [as_landmark(group_item(
        1,
        house_at(100.0, 58.5),
        &models[0],
        0.0,
        0.0,
    ))];
    let mut space = before.clone();
    let built = place_group(&items, &mut space, &mut ground, &set);
    let Some((p, yaw)) = stood(&built[0]) else {
        panic!("the landmark stands nowhere: {:?}", built[0]);
    };
    assert!(p.1 > 53.5, "the landmark crossed the road: {p:?}");
    assert_eq!(stands_as(&built[0]), Some("b.p3d".to_string()));
    // the smaller one stands in the band of its own side
    let rect = footprint(&models[1].shape, p, yaw);
    assert!(rect.centre.1 + rect.half.1 < 62.0, "{rect:?}");
    assert!(open(&before, rect, false), "{rect:?} is not free");
}

#[test]
fn a_landmark_that_only_fits_smaller_comes_before_the_house_that_wants_its_place() {
    // the only free ground is the pocket south of the road: it holds the smaller model of the landmark or the house,
    // and the house would fit there at once
    let mut space = Space::new(&a_pocket_south_of_a_road(), MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [
        house_model("big.p3d", 16.0, 12.0, 6.0),
        house_model("small.p3d", 8.0, 8.0, 6.0),
    ];
    let set = ModelSet::new(&models);
    let items = [
        as_landmark(group_item(
            1,
            rect((100.0, 38.0), EAST, 16.0, 12.0),
            &models[0],
            0.0,
            0.0,
        )),
        group_item(
            2,
            rect((100.0, 38.0), EAST, 8.0, 8.0),
            &models[1],
            REACH_M,
            80.0,
        ),
    ];
    let built = place_group(&items, &mut space, &mut ground, &set);
    assert_eq!(
        stands_as(&built[0]),
        Some("small.p3d".to_string()),
        "the landmark takes the pocket: {built:?}"
    );
    assert!(
        matches!(built[1], Build::Dropped(_)),
        "and the house goes: {built:?}"
    );
}

#[test]
fn a_house_never_crosses_a_main_road() {
    // the surroundings of the house that crosses a small road, the same open ground south of it, but the road a main
    // one: a main road's line is crossed by nobody, so the house stays on its own side and has no place there
    let around = north_side_is_a_lot_across_a_main_road();
    let mut space = Space::new(&around, MAP);
    assert!(space.crosses_road((100.0, 59.5), (100.0, 39.5)));
    assert!(space.crosses_main_road((100.0, 59.5), (100.0, 39.5)));
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let items = [group_item(
        1,
        house_at(100.0, 59.5),
        &models[0],
        REACH_M,
        80.0,
    )];
    let built = place_group(&items, &mut space, &mut ground, &set);
    assert!(
        matches!(built[0], Build::Dropped(NoPlace::Room | NoPlace::Ground)),
        "{:?}",
        built[0]
    );
}

// ---- an ordinary building across a small road (design 6.7, rule 3, the last resort) ----

/// [`place_group`] for one group and then [`last_resort`] over what is left of it, as the stage does for the whole map
/// after all its groups: the fates in the order of the items.
fn place_all<'a>(
    items: &[GroupItem<'a>],
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
) -> Vec<Build<'a>> {
    let mut built = place_group(items, space, ground, set);
    let mut left: Vec<GroupItem<'a>> = Vec::new();
    let mut at: Vec<usize> = Vec::new();
    for (i, one) in built.iter().enumerate() {
        if matches!(one, Build::Dropped(_))
            && let Some(item) = items.get(i)
        {
            left.push(item.clone());
            at.push(i);
        }
    }
    let placed = last_resort(&left, space, ground, set, &Stop::NEVER).unwrap();
    for (one, i) in placed.into_iter().zip(at) {
        if let Some(slot) = built.get_mut(i) {
            *slot = one;
        }
    }
    built
}

/// [`north_side_is_a_lot`] with the road a main one.
fn north_side_is_a_lot_across_a_main_road() -> Surroundings {
    let mut around = north_side_is_a_lot();
    for line in &mut around.lines {
        line.main = true;
    }
    around
}

/// A small road at y = 50 with a lot over all of its north side, and south of it a lot everywhere but a yard 40 m wide
/// and 16.5 m deep from x = 80 to 120: a big building stands there and one house beside it, nothing else.
fn a_yard_south_of_a_road() -> Surroundings {
    let mut around = north_side_is_a_lot();
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 0.0), (256.0, 0.0), (256.0, 30.0), (0.0, 30.0)],
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 30.0), (80.0, 30.0), (80.0, 46.5), (0.0, 46.5)],
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &[(120.0, 30.0), (256.0, 30.0), (256.0, 46.5), (120.0, 46.5)],
        Vec::new(),
    ));
    around
}

#[test]
fn a_house_crosses_a_small_road_when_nothing_else_is_left() {
    // the surroundings of the landmark that crosses: the north side of a small road is a lot, the south side is open
    let around = north_side_is_a_lot();
    let before = Space::new(&around, MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let items = [group_item(
        1,
        house_at(100.0, 59.5),
        &models[0],
        REACH_M,
        80.0,
    )];
    let mut space = before.clone();
    let built = place_all(&items, &mut space, &mut ground, &set);
    let Some((p, yaw)) = stood(&built[0]) else {
        panic!("the house stands nowhere: {:?}", built[0]);
    };
    assert!(p.1 < 50.0, "the house did not cross the road: {p:?}");
    // off the road and its keep, but for what the placement may leave itself
    let rect = footprint(&items[0].built.shape().unwrap(), p, yaw);
    assert!(
        before
            .conflicts(&rect, false)
            .iter()
            .all(|(amount, _)| *amount <= LEFT_M + 1e-9),
        "{rect:?} is not free"
    );
    assert!(
        distance(p, items[0].item.wish.centre) <= REACH_M + 1e-9,
        "{p:?} is further than the reach"
    );
}

#[test]
fn a_house_with_a_place_on_its_side_stays_there() {
    // a lot patch 10 m wide on the north side of a small road: the house has no place at its wish, but one 11 m to
    // either side on its own side, and the south side of the road is open
    let mut around = road(&[(0.0, 50.0), (500.0, 50.0)], 3.5);
    around.kept.push(ring(
        KeepKind::Lot,
        &[(95.0, 53.5), (105.0, 53.5), (105.0, 70.0), (95.0, 70.0)],
        Vec::new(),
    ));
    let before = Space::new(&around, MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let items = [group_item(
        1,
        house_at(100.0, 59.5),
        &models[0],
        REACH_M,
        80.0,
    )];
    let mut space = before.clone();
    let built = place_all(&items, &mut space, &mut ground, &set);
    let Some((p, yaw)) = stood(&built[0]) else {
        panic!("the house stands nowhere: {:?}", built[0]);
    };
    assert!(p.1 > 53.5, "the house crossed the road: {p:?}");
    let rect = footprint(&items[0].built.shape().unwrap(), p, yaw);
    assert!(
        before
            .conflicts(&rect, false)
            .iter()
            .all(|(amount, _)| *amount <= LEFT_M + 1e-9),
        "{rect:?} is not free"
    );
}

#[test]
fn crossing_takes_no_ground_from_the_others() {
    // the north side of the road is a lot, so the house has no place of its own; south of the road a yard holds a big
    // building and one place beside it
    let around = a_yard_south_of_a_road();
    let before = Space::new(&around, MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let models = [
        house_model("a.p3d", 10.0, 8.0, 6.0),
        house_model("big.p3d", 14.0, 10.0, 6.0),
    ];
    let set = ModelSet::new(&models);
    let big = group_item(
        2,
        rect((92.0, 38.0), EAST, 14.0, 10.0),
        &models[1],
        30.0,
        420.0,
    );
    let house = group_item(1, house_at(100.0, 59.5), &models[0], REACH_M, 80.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let mut space = before.clone();
    let built = place_all(&[big.clone(), house.clone()], &mut space, &mut ground, &set);
    // what stands without the crossing house is the same, to the bit
    let mut alone_ground = Ground::new(&hm, &free_ground(&hm));
    let mut alone_space = before.clone();
    let alone = place_group(&[big], &mut alone_space, &mut alone_ground, &set);
    assert_eq!(built[0], alone[0], "the crossing house moved the big one");
    // and the house takes the place beside it, on the other side of the road
    let Some((p, yaw)) = stood(&built[1]) else {
        panic!("the house stands nowhere: {:?}", built[1]);
    };
    assert!(p.1 < 46.5, "the house did not cross the road: {p:?}");
    let rect = footprint(&models[0].shape, p, yaw);
    let Some((other, _)) = stood(&built[0]) else {
        panic!("the big building stands nowhere: {:?}", built[0]);
    };
    let big_rect = footprint(&models[1].shape, other, yaw);
    assert!(
        overlap_area(&rect, &big_rect) < 0.01,
        "{rect:?} on {big_rect:?}"
    );
    assert!(
        before
            .conflicts(&rect, false)
            .iter()
            .all(|(amount, _)| *amount <= LEFT_M + 1e-9),
        "{rect:?} is not free"
    );
}

#[test]
fn a_landmark_across_the_road_comes_before_its_group() {
    // a landmark north of the road whose own side is a lot, a farm house south of it that fits nowhere, and a barn
    // that could take the only free ground there: the landmark takes it first, so nothing stands on anything
    let around = a_pocket_south_of_a_road();
    let before = Space::new(&around, MAP);
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let models = [
        house_model("a.p3d", 8.0, 8.0, 6.0),
        house_model("big.p3d", 14.0, 10.0, 6.0),
    ];
    let set = ModelSet::new(&models);
    let items = [
        as_landmark(group_item(1, house_at(100.0, 59.5), &models[0], 0.0, 0.0)),
        group_item(
            2,
            rect((100.0, 40.0), EAST, 14.0, 10.0),
            &models[1],
            30.0,
            420.0,
        ),
        group_item(3, house_at(140.0, 40.0), &models[0], 60.0, 64.0),
    ];
    let mut space = before.clone();
    let built = place_group(&items, &mut space, &mut ground, &set);
    let Some((p, yaw)) = stood(&built[0]) else {
        panic!("the landmark stands nowhere: {:?}", built[0]);
    };
    assert!(p.1 < 46.5, "the landmark crossed the road: {p:?}");
    assert!(open(&before, footprint(&models[0].shape, p, yaw), false));
    // the ground it took is taken: no other building of the group stands, and nothing stands on anything
    assert_eq!(
        built.iter().filter(|one| stood(one).is_some()).count(),
        1,
        "{built:?}"
    );
    let mut placed: Vec<Rect> = Vec::new();
    for (i, build) in built.iter().enumerate() {
        let Some((centre, turn)) = stood(build) else {
            continue;
        };
        let shape = items[i].built.shape().unwrap();
        let rect = footprint(&shape, centre, turn);
        for other in &placed {
            assert!(overlap_area(&rect, other) < 0.01, "{i}: {rect:?}");
        }
        placed.push(rect);
    }
}

/// Two lots 11 m apart across y, the map open to the east and west: only a model 8 m or less deep fits between them.
fn a_gap_across_y() -> Space {
    let square =
        |x: f64, y: f64, w: f64, h: f64| vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    let mut around = Surroundings::default();
    around.kept.push(ring(
        KeepKind::Lot,
        &square(60.0, 60.0, 80.0, 35.0),
        Vec::new(),
    ));
    around.kept.push(ring(
        KeepKind::Lot,
        &square(60.0, 106.0, 80.0, 35.0),
        Vec::new(),
    ));
    Space::new(&around, MAP)
}

/// The path of what stands, or None when it is dropped.
fn stands_as(build: &Build<'_>) -> Option<String> {
    match build {
        Build::Stands { standing, .. } => Some(standing.path()),
        Build::Dropped(_) => None,
    }
}

#[test]
fn another_model_is_neither_much_smaller_nor_larger_than_the_building() {
    // Ruling 63: a stepped model has each side at most 1.25 times and at least 0.5 times the side of the real
    // building, long with long and short with short; a landmark may be much smaller, a palace has no limit.
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    // 8 by 13 m is deeper than the 8 m the lots leave: whatever stands in its place has been stepped to
    let chosen = house_model("a.p3d", 8.0, 13.0, 7.0);
    // 0.5 by 0.375 of a real 10 by 8 m building, and 1.4 by 0.5 of it
    let small = house_model("c.p3d", 4.0, 3.0, 4.0);
    let large = house_model("d.p3d", 14.0, 4.0, 4.0);
    let only = |models: &[BuildingModel], wall: Rect, landmark: bool| {
        let set = ModelSet::new(models);
        let wish = rect((100.0, 100.5), EAST, 16.0, 6.0);
        let mut built = group_item(1, wish, &models[0], 1.0, 80.0);
        built.wall = wall;
        built.landmark = landmark;
        let mut space = a_gap_across_y();
        let mut ground = Ground::new(&hm, &free_ground(&hm));
        let one = place_group(&[built], &mut space, &mut ground, &set);
        stands_as(&one[0])
    };
    let smaller = [chosen.clone(), small.clone()];
    let larger = [chosen.clone(), large.clone()];
    // with the real building 5 by 4 m half sides, 2 by 1.5 is too small and 7 by 2 half sides too large
    assert_eq!(only(&smaller, house_at(100.0, 100.5), false), None);
    assert_eq!(only(&larger, house_at(100.0, 100.5), false), None);
    // but a real building of half sides 3 by 2.4 takes the small one, and one of 6 by 4 the large one, so it is the
    // rule and nothing else that refused them
    assert_eq!(
        only(&smaller, rect((100.0, 100.5), EAST, 6.0, 4.8), false),
        Some("c.p3d".to_string())
    );
    assert_eq!(
        only(&larger, rect((100.0, 100.5), EAST, 12.0, 8.0), false),
        Some("d.p3d".to_string())
    );
    // a landmark may be much smaller
    assert_eq!(
        only(&smaller, house_at(100.0, 100.5), true),
        Some("c.p3d".to_string())
    );
}

#[test]
fn a_stand_in_as_tall_as_the_first_is_tried() {
    // Ruling 64: height is of no account for the models that may stand in; only the outline helps with room and ground
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    // 10 by 13 m is deeper than the 8 m the lots leave, and taller than both models that could stand in
    let first = house_model("first.p3d", 10.0, 13.0, 6.0);
    // allowed, and taller than the first one: found only when height is not the order of the search
    let taller = house_model("taller.p3d", 8.0, 7.0, 9.0);
    // too small for the real building, and the one a search by height tries first
    let tiny = house_model("tiny.p3d", 4.0, 3.0, 5.0);
    let models = [first, taller, tiny];
    let set = ModelSet::new(&models);
    let wish = rect((100.0, 100.5), EAST, 16.0, 8.0);
    let mut built = group_item(1, wish, &models[0], 1.0, 80.0);
    built.wall = house_at(100.0, 100.5);
    let mut space = a_gap_across_y();
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let one = place_group(&[built], &mut space, &mut ground, &set);
    assert_eq!(stands_as(&one[0]), Some("taller.p3d".to_string()));
}

#[test]
fn what_is_taken_is_what_stands() {
    let hm = buildings::terrain(SIDE_M, 4.0, |x, y| 10.0 + 0.12 * x + 0.08 * y);
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let mut around = Surroundings::default();
    add_road(&mut around, &[(0.0, 90.0), (500.0, 90.0)], 3.5, false);
    let before = Space::new(&around, MAP);
    let items: Vec<GroupItem<'_>> = (0..6)
        .map(|i| {
            let f = num(i);
            group_item(
                i,
                house_at(100.0 + 12.0 * f, 100.0 + 3.0 * f),
                &models[0],
                30.0,
                80.0,
            )
        })
        .collect();
    let mut ground = Ground::new(&hm, &free_ground(&hm));
    let mut space = before.clone();
    let built = place_group(&items, &mut space, &mut ground, &set);
    let (finished, _) = ground.finish();
    let mut placed = Vec::new();
    for (i, build) in built.iter().enumerate() {
        let Some((centre, yaw)) = stood(build) else {
            continue;
        };
        let Build::Stands { standing, seat, .. } = build else {
            continue;
        };
        let shape = standing.shape().unwrap();
        let rect = footprint(&shape, centre, yaw);
        // nothing of what stood before the group is in the way
        let left = before.conflicts(&rect, false);
        assert!(left.iter().all(|c| c.0 <= SLACK + 1e-9), "{i}: {left:?}");
        // the ground is as the seat asked
        let parts = standing.placed(centre, yaw);
        assert_eq!(check(&finished, &parts, seat.zero_m), None, "{i}");
        for (a, _) in &placed {
            assert!(overlap_area(&rect, a) < 0.01, "{i} on {a:?}");
        }
        placed.push((rect, parts));
    }
    assert!(placed.len() >= 4, "{} of 6", placed.len());
}

#[test]
fn the_group_does_not_depend_on_the_order() {
    let hm = buildings::terrain(SIDE_M, 4.0, |x, _| 10.0 + 0.1 * x);
    let models = [
        house_model("a.p3d", 10.0, 8.0, 6.0),
        house_model("b.p3d", 8.0, 6.0, 4.0),
    ];
    let set = ModelSet::new(&models);
    let items = [
        group_item(1, house_at(100.0, 100.0), &models[0], 30.0, 80.0),
        group_item(2, house_at(104.0, 102.0), &models[0], 30.0, 80.0),
        group_item(3, house_at(109.0, 99.0), &models[0], 30.0, 40.0),
        // a landmark whose own side of a road at y = 20 is a lot: it takes a place across the road
        as_landmark(group_item(4, house_at(100.0, 29.5), &models[0], 0.0, 0.0)),
        // and a house in the same lot, which crosses the same road as the last resort
        group_item(5, house_at(140.0, 29.5), &models[0], REACH_M, 80.0),
    ];
    let mut around = road(&[(0.0, 20.0), (500.0, 20.0)], 3.5);
    around.kept.push(ring(
        KeepKind::Lot,
        &[(0.0, 23.5), (200.0, 23.5), (200.0, 60.0), (0.0, 60.0)],
        Vec::new(),
    ));
    let once = |order: &[usize]| -> Vec<(usize, String)> {
        let chosen: Vec<GroupItem<'_>> = order
            .iter()
            .filter_map(|&i| items.get(i).cloned())
            .collect();
        let sites: Vec<usize> = chosen.iter().map(|g| g.item.site).collect();
        let mut ground = Ground::new(&hm, &free_ground(&hm));
        let mut space = Space::new(&around, MAP);
        let built = place_all(&chosen, &mut space, &mut ground, &set);
        let mut out: Vec<(usize, String)> = sites
            .into_iter()
            .zip(built.iter().map(|build| match build {
                Build::Stands {
                    centre, yaw, seat, ..
                } => format!(
                    "{:.3} {:.3} {:.3} {:.3}",
                    centre.0, centre.1, yaw, seat.zero_m
                ),
                Build::Dropped(why) => format!("{why:?}"),
            }))
            .collect();
        out.sort();
        out
    };
    assert_eq!(once(&[0, 1, 2, 3, 4]), once(&[0, 1, 2, 3, 4]));
    // the same places whatever the order of the buildings in the list, a landmark and a house across the road too
    assert_eq!(once(&[0, 1, 2, 3, 4]), once(&[4, 3, 2, 1, 0]));
}

// --- the threads and the places (Task 21a) ---

/// How far apart the rings of places are, and how many directions each has: the rule of [`naves_core::buildings::spread`],
/// written out here so that the plain search below can be held against it.
const RING_M: f64 = 2.0;
const DIRECTIONS: u32 = 16;

/// The places a building is tried at, the wish first and then the rings around it, as the placement has them.
fn rings_of(wish: Point, reach_m: f64) -> Vec<Point> {
    let mut out = vec![wish];
    let mut around = RING_M;
    while around <= reach_m {
        for d in 0..DIRECTIONS {
            let turn = f64::from(d) * std::f64::consts::TAU / f64::from(DIRECTIONS);
            out.push((wish.0 + around * turn.sin(), wish.1 + around * turn.cos()));
        }
        around += RING_M;
    }
    out
}

/// [`place_group`] and then [`last_resort`] over what it left, as the stage does, all of it asked by `threads` threads:
/// the buildings of the group and the last resort, each in the order of the items.
fn placed_by<'a>(
    threads: usize,
    items: &[GroupItem<'a>],
    space: &Space,
    ground: &Ground<'_>,
    set: &ModelSet<'a>,
) -> (Vec<Build<'a>>, Vec<Build<'a>>) {
    let pool = ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    let mut space = space.clone();
    let mut ground = ground.clone();
    pool.install(|| {
        let group = place_group(items, &mut space, &mut ground, set);
        let left: Vec<GroupItem<'a>> = items
            .iter()
            .zip(&group)
            .filter(|(_, build)| matches!(build, Build::Dropped(_)))
            .map(|(item, _)| item.clone())
            .collect();
        let resort = if left.is_empty() {
            Vec::new()
        } else {
            last_resort(&left, &mut space, &mut ground, set, &Stop::NEVER).unwrap()
        };
        (group, resort)
    })
}

/// The place the last resort takes for `g`, worked out plainly: every version the building may stand as, in its order,
/// and around each the wish and then the rings, the first place that is free and stands — first without a road, and if
/// there is none at all, across a small one. `None` where there is none.
fn plain_across_the_road<'a>(
    g: &GroupItem<'a>,
    space: &Space,
    ground: &Ground<'_>,
    set: &ModelSet<'a>,
) -> Option<(Built<'a>, f64, Point, Seat)> {
    let centre = g.item.wish.centre;
    let mut versions: Vec<Built<'a>> = vec![g.built.clone()];
    if let Built::Model(first) = &g.built {
        versions.extend(
            stand_ins(first, &g.wall, g.landmark, g.look, set)
                .into_iter()
                .map(Built::Model),
        );
    }
    for across_small in [false, true] {
        for (n, candidate) in versions.iter().enumerate() {
            let Some(shape) = candidate.shape() else {
                continue;
            };
            let turn = if n == 0 {
                g.yaw
            } else {
                best_yaw(&shape, centre, &g.wall, g.road, g.yard, space)
            };
            for p in rings_of(centre, g.item.reach_m) {
                let over = if across_small {
                    space.crosses_main_road(centre, p)
                } else {
                    space.crosses_road(centre, p)
                };
                if over {
                    continue;
                }
                let rect = footprint(&shape, p, turn);
                if space.overlaps_a_building(&rect)
                    || space
                        .bumps(&rect, g.item.row_house)
                        .iter()
                        .any(|&(amount, _)| amount > LEFT_M)
                {
                    continue;
                }
                let Ok(taken) = ground.seat(&candidate.placed(p, turn), g.max_move_m) else {
                    continue;
                };
                return Some((candidate.clone(), turn, p, taken));
            }
        }
    }
    None
}

/// The last resort over `items` written out in the test: the more important first, each taking its room in the space and
/// its seat in the ground as the ones before it left them. The model, the place and the turn of each that stands.
fn plain_last_resort<'a>(
    items: &[GroupItem<'a>],
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
) -> Vec<Option<(String, Point, f64)>> {
    let mut out: Vec<Option<(String, Point, f64)>> = vec![None; items.len()];
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        let key = |i: usize| {
            items.get(i).map_or((0.0, usize::MAX, usize::MAX), |g| {
                (g.item.worth, g.item.site, i)
            })
        };
        let (wa, sa, ia) = key(a);
        let (wb, sb, ib) = key(b);
        wb.total_cmp(&wa).then(sa.cmp(&sb)).then(ia.cmp(&ib))
    });
    for at in order {
        let Some(g) = items.get(at) else {
            continue;
        };
        let Some((built, turn, p, taken)) = plain_across_the_road(g, space, ground, set) else {
            continue;
        };
        let Some(shape) = built.shape() else {
            continue;
        };
        let kept = if g.landmark {
            landmark_fronts(&shape, p, turn, g.road, g.yard)
        } else {
            fronts(&shape, p, turn)
        };
        space.take(footprint(&shape, p, turn), &kept, g.item.row_house);
        ground.take(&taken);
        if let Some(slot) = out.get_mut(at) {
            *slot = Some((built.path(), p, turn));
        }
    }
    out
}

/// What a [`Build`] made of a building, for a comparison: its model, its place and its turn, or that it has no place.
fn model_and_place(build: &Build<'_>) -> Option<(String, Point, f64)> {
    match build {
        Build::Stands {
            standing,
            centre,
            yaw,
            ..
        } => Some((standing.path(), *centre, *yaw)),
        Build::Dropped(_) => None,
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        rng_seed: RngSeed::Fixed(20_261_230),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/buildings-place.txt",
        ))),
        ..ProptestConfig::default()
    })]

    /// The buildings of a group on a slope with roads stand where they stand, and the ones left over take the place the
    /// last resort finds for them, whether one thread asks or eight: the places of one building are asked side by side,
    /// and of those that take it the first in order stands.
    #[test]
    fn the_places_do_not_depend_on_the_threads(
        group in prop::collection::vec(
            (40.0..160.0_f64, 40.0..160.0_f64, 0_usize..2, 0.0..3.2_f64,
             4.0..14.0_f64, 3.0..8.0_f64, 0.0..30.0_f64, 1.0..400.0_f64),
            1..5),
        roads in prop::collection::vec(
            ((0.0..200.0_f64, 0.0..200.0_f64),
             (0.0..200.0_f64, 0.0..200.0_f64), 2.0..5.0_f64, any::<bool>()),
            0..3),
        slope in 0.0..0.5_f64,
    ) {
        let hm = buildings::terrain(SIDE_M, 4.0, |x, y| 10.0 + slope * (x + y));
        let models = [
            house_model("a.p3d", 10.0, 8.0, 6.0),
            house_model("b.p3d", 8.0, 6.0, 4.0),
        ];
        let set = ModelSet::new(&models);
        let mut around = Surroundings::default();
        for (a, b, half, main) in roads {
            add_road(&mut around, &[a, b], half, main);
        }
        let space = Space::new(&around, MAP);
        let ground = Ground::new(&hm, &free_ground(&hm));
        let items: Vec<GroupItem<'_>> = group
            .iter()
            .enumerate()
            .map(|(i, &(x, y, which, turn, long, short, reach, worth))| {
                let model = models.get(which).unwrap_or(&models[0]);
                let wish = rect((x, y), (turn.cos(), turn.sin()), long.max(short), short);
                group_item(i, wish, model, reach, worth)
            })
            .collect();
        let alone = placed_by(1, &items, &space, &ground, &set);
        let many = placed_by(8, &items, &space, &ground, &set);
        prop_assert_eq!(&alone, &many, "the group of {} buildings", items.len());
    }

    /// The last resort over a group of a map takes the place a search written out here finds: every version of the
    /// building in its order, the wish and then the rings around it, the first place that is free and stands, first
    /// without a road and, if there is none, across a small one — the more important building first, each on what the
    /// ones before it left.
    #[test]
    fn the_last_resort_takes_what_a_plain_search_takes(
        group in prop::collection::vec(
            (40.0..160.0_f64, 40.0..160.0_f64, 0_usize..2, 0.0..3.2_f64,
             4.0..14.0_f64, 3.0..8.0_f64, 0.0..30.0_f64, 1.0..400.0_f64, any::<bool>()),
            1..4),
        roads in prop::collection::vec(
            ((0.0..200.0_f64, 0.0..200.0_f64), (0.0..200.0_f64, 0.0..200.0_f64), 2.0..5.0_f64, any::<bool>()),
            0..3),
        slope in 0.0..0.5_f64,
    ) {
        let hm = buildings::terrain(SIDE_M, 4.0, |x, y| 10.0 + slope * (x * 0.5 + y));
        let models = [
            house_model("a.p3d", 10.0, 8.0, 6.0),
            house_model("b.p3d", 8.0, 6.0, 4.0),
        ];
        let set = ModelSet::new(&models);
        let mut around = Surroundings::default();
        for (a, b, half, main) in roads {
            add_road(&mut around, &[a, b], half, main);
        }
        let space = Space::new(&around, MAP);
        let ground = Ground::new(&hm, &free_ground(&hm));
        let items: Vec<GroupItem<'_>> = group
            .iter()
            .enumerate()
            .map(|(i, &(x, y, which, turn, long, short, reach, worth, landmark))| {
                let model = models.get(which).unwrap_or(&models[0]);
                let wish = rect((x, y), (turn.cos(), turn.sin()), long.max(short), short);
                let item = group_item(i, wish, model, reach, worth);
                if landmark { as_landmark(item) } else { item }
            })
            .collect();
        let mut mine = space.clone();
        let mut my_ground = ground.clone();
        let found = last_resort(&items, &mut mine, &mut my_ground, &set, &Stop::NEVER).unwrap();
        let mut theirs = space.clone();
        let mut their_ground = ground.clone();
        let plain = plain_last_resort(&items, &mut theirs, &mut their_ground, &set);
        for (i, (one, other)) in found.iter().zip(&plain).enumerate() {
            let mine = model_and_place(one);
            let theirs = other
                .as_ref()
                .map(|(path, p, turn)| (path.clone(), *p, *turn));
            prop_assert_eq!(mine, theirs, "building {} of {}", i, items.len());
        }
    }
}

#[test]
fn the_last_resort_moves_a_house_out_of_a_lot() {
    // flat ground, a lot over the wish and all the rings nearer than its edge: the house takes the nearest place where it
    // is free, which is the place the plain search of the test finds, and it is off its wish there
    let hm = buildings::terrain(SIDE_M, 4.0, |_, _| 10.0);
    let models = [house_model("a.p3d", 10.0, 8.0, 6.0)];
    let set = ModelSet::new(&models);
    let mut around = Surroundings::default();
    around.kept.push(ring(
        KeepKind::Lot,
        &[(80.0, 80.0), (120.0, 80.0), (120.0, 120.0), (80.0, 120.0)],
        Vec::new(),
    ));
    let space = Space::new(&around, MAP);
    let ground = Ground::new(&hm, &free_ground(&hm));
    let items = [group_item(
        0,
        house_at(100.0, 100.0),
        &models[0],
        REACH_M,
        80.0,
    )];
    let mut my_space = space.clone();
    let mut my_ground = ground.clone();
    let found = last_resort(&items, &mut my_space, &mut my_ground, &set, &Stop::NEVER).unwrap();
    let mut their_space = space.clone();
    let mut their_ground = ground.clone();
    let plain = plain_last_resort(&items, &mut their_space, &mut their_ground, &set);
    assert_eq!(
        model_and_place(&found[0]),
        plain[0].clone(),
        "the place the plain search finds"
    );
    let Some((_, p, _)) = model_and_place(&found[0]) else {
        panic!("the house stands");
    };
    assert!(p.1 > 120.0 || p.0 > 120.0, "off the lot: {p:?}");
}
