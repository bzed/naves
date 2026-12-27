// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The towers of the high voltage lines on the map (design 5.2 to 5.8).

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers index slices of known length and fail loudly"
)]

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{Override, PinnedEdit};
use naves_core::power::clearance::DeckSurface;
use naves_core::power::models::{HV_TOWER, WOOD5, WOOD5_END};
use naves_core::power::poles::{Pole, PoleGround, PowerNet};
use naves_core::power::wires::{WIRE_MAIN, span_conductors};
use naves_core::power::{LineClass, PowerBuilt, PowerInput, build};
use naves_core::project::Project;
use naves_core::surround::{KeepKind, KeptShape, Outline, Surroundings, power_surroundings};
use naves_core::validate::Rule;
use naves_formats::osm::{Node, OsmData, Way};

fn frame() -> MapGeo {
    MapGeo::new(&Project::new("P", 47.55, 12.975, 2000.0)).expect("a frame")
}

#[derive(Default, Clone)]
struct Scene(OsmData);

impl Scene {
    fn node(&mut self, id: i64, x: f64, y: f64, power: &str) {
        let (lat, lon) = frame().to_geo(x, y).expect("a place");
        let tags = if power.is_empty() {
            std::collections::BTreeMap::new()
        } else {
            [("power".to_string(), power.to_string())].into()
        };
        self.0.nodes.insert(id, Node { id, lat, lon, tags });
    }

    fn way(&mut self, id: i64, power: &str, nodes: &[i64]) {
        let tags = [("power".to_string(), power.to_string())].into();
        let way = Way {
            id,
            nodes: nodes.to_vec(),
            tags,
        };
        self.0.ways.insert(id, way);
    }
}

/// A `line` as way `way` with mapped towers at `places`, with node ids from `first`.
fn large(s: &mut Scene, way: i64, first: i64, places: &[(f64, f64)]) {
    let nodes: Vec<i64> = (first..)
        .zip(places)
        .map(|(id, &(x, y))| {
            s.node(id, x, y, "tower");
            id
        })
        .collect();
    s.way(way, "line", &nodes);
}

fn line_at(places: &[(f64, f64)]) -> Scene {
    let mut s = Scene::default();
    large(&mut s, 20, 1, places);
    s
}

fn east(xs: &[f64]) -> Scene {
    line_at(&xs.iter().map(|&x| (x, 500.0)).collect::<Vec<_>>())
}

fn terrain(of: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = 1024_u32;
    let cell = frame().map_size_m() / f64::from(size - 1);
    #[expect(clippy::cast_possible_truncation, reason = "a test height")]
    let h = (0..size)
        .flat_map(|row| (0..size).map(move |col| (col, row)))
        .map(|(col, row)| of(f64::from(col) * cell, f64::from(row) * cell) as f32)
        .collect();
    #[expect(clippy::cast_possible_truncation, reason = "a test cell")]
    let cell_m = cell as f32;
    Heightmap { size, cell_m, h }
}

/// A ridge `high` above 100 m along north-south at `at`, flat for `flat_m` to each side, gone `side_m` further.
fn ridge(x: f64, at: f64, high: f64, flat_m: f64, side_m: f64) -> f64 {
    let off = ((x - at).abs() - flat_m).max(0.0);
    high * (1.0 - off / side_m).max(0.0)
}

struct World {
    surroundings: Surroundings,
    heightmap: Heightmap,
    decks: Vec<DeckSurface>,
    roofs: Vec<DeckSurface>,
}

impl World {
    fn flat() -> World {
        World {
            surroundings: Surroundings::default(),
            heightmap: terrain(|_, _| 100.0),
            decks: Vec::new(),
            roofs: Vec::new(),
        }
    }

    fn build(&self, scene: &Scene, edits: &[PinnedEdit]) -> PowerBuilt {
        let frame = frame();
        build(&PowerInput {
            osm: &scene.0,
            frame: &frame,
            ground: PoleGround {
                surroundings: &self.surroundings,
                heightmap: &self.heightmap,
                map_size_m: frame.map_size_m(),
                scale_h: 1.0,
            },
            placed: &Surroundings::default(),
            decks: &self.decks,
            roofs: &self.roofs,
            edits,
        })
    }
}

fn lot(x0: f64, y0: f64, x1: f64, y1: f64) -> KeptShape {
    KeptShape {
        kind: KeepKind::Lot,
        outline: Outline::Ring {
            outer: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
            holes: Vec::new(),
        },
        trees_m: 1.0,
        bushes_m: 1.0,
        way: None,
        crown_air_m: None,
    }
}

/// The same ring, kept free by the ground in front of a door.
fn front(x0: f64, y0: f64, x1: f64, y1: f64) -> KeptShape {
    KeptShape {
        kind: KeepKind::Entrance,
        ..lot(x0, y0, x1, y1)
    }
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn xs(net: &PowerNet) -> Vec<f64> {
    let mut xs: Vec<f64> = net
        .poles
        .iter()
        .map(|p| (p.at.0 * 10.0).round() / 10.0)
        .collect();
    xs.sort_by(f64::total_cmp);
    xs
}

fn pole<'a>(net: &'a PowerNet, id: &str) -> &'a Pole {
    net.poles
        .iter()
        .find(|p| p.id.to_string() == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

fn count(built: &PowerBuilt, rule: Rule) -> usize {
    built.violations.iter().filter(|v| v.rule == rule).count()
}

fn all_towers(net: &PowerNet) {
    for p in &net.poles {
        assert_eq!(p.model, HV_TOWER.path, "{p:?}");
        assert_eq!(p.class, LineClass::High);
    }
}

#[test]
fn a_large_line_gets_towers_at_its_nodes() {
    let mut s = Scene::default();
    s.node(1, 200.0, 500.0, "tower");
    s.node(2, 400.0, 500.0, "pole");
    s.node(3, 600.0, 500.0, "");
    s.node(4, 600.0, 700.0, "");
    s.way(20, "line", &[1, 2, 3, 4]);
    let built = World::flat().build(&s, &[]);
    let mut ids: Vec<String> = built.net.poles.iter().map(|p| p.id.to_string()).collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "power/node/1/0",
            "power/node/2/0",
            "power/node/3/0",
            "power/node/4/0"
        ]
    );
    all_towers(&built.net);
    assert_eq!(built.net.spans.len(), 3);
    assert!(
        built
            .net
            .spans
            .iter()
            .all(|s| s.wired && s.class == LineClass::High)
    );
    // at 1.5 % sag, a chain from 100 m on: seven wires per span, each of one, two or three pieces
    assert_eq!(built.wires.len(), 7 * (2 + 2 + 2));
    assert_eq!(
        built.wires.iter().filter(|w| w.model == WIRE_MAIN).count(),
        6
    );
    assert_eq!(built.report.poles, 4);
    assert_eq!(built.report.added, 0);
    for p in &built.net.poles {
        assert!((p.foot_m - 100.0).abs() < 0.01);
    }
}

#[test]
fn a_tower_stands_on_the_lowest_ground_under_its_base() {
    let world = World {
        heightmap: terrain(|x, _| 100.0 + x * 0.1),
        ..World::flat()
    };
    let built = world.build(&east(&[200.0, 400.0]), &[]);
    let foot = pole(&built.net, "power/node/1/0").foot_m;
    assert!(
        (foot - (100.0 + 0.1 * (200.0 - HV_TOWER.half_base_m))).abs() < 0.05,
        "{foot}"
    );
}

#[test]
fn a_300_m_span_has_no_added_tower_and_a_chain() {
    let built = World::flat().build(&east(&[200.0, 500.0]), &[]);
    assert_eq!(xs(&built.net), [200.0, 500.0]);
    assert_eq!(built.net.spans.len(), 1);
    assert_eq!(built.wires.len(), 21);
    assert_eq!(built.violations, []);
}

/// The unit x axis of the model in (east, north).
fn x_axis(p: &Pole) -> (f64, f64) {
    (p.yaw.cos(), -p.yaw.sin())
}

#[test]
fn a_tower_faces_along_its_line() {
    let ends = World::flat().build(&east(&[200.0, 400.0]), &[]);
    for p in &ends.net.poles {
        assert!(x_axis(p).1.abs() < 1e-6, "{p:?}");
    }
    // a bend of 90 degrees: the mean of the two directions of travel
    let built = World::flat().build(
        &line_at(&[(200.0, 500.0), (400.0, 500.0), (400.0, 700.0)]),
        &[],
    );
    let (x, y) = x_axis(pole(&built.net, "power/node/2/0"));
    let h = std::f64::consts::FRAC_1_SQRT_2;
    assert!((x * h + y * h).abs() > 1.0 - 1e-6, "{x} {y}");
}

/// Whether the segments `a` and `b` cross in the plan.
fn cross(a: [(f64, f64); 2], b: [(f64, f64); 2]) -> bool {
    let turn = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    turn(a[0], a[1], b[0]) * turn(a[0], a[1], b[1]) < 0.0
        && turn(b[0], b[1], a[0]) * turn(b[0], b[1], a[1]) < 0.0
}

#[test]
fn a_sharp_bend_swaps_no_sides_of_a_tower() {
    for degrees in [90.0_f64, 120.0, 160.0] {
        let turn = degrees.to_radians();
        let built = World::flat().build(
            &line_at(&[
                (300.0, 500.0),
                (500.0, 500.0),
                (500.0 + 200.0 * turn.cos(), 500.0 + 200.0 * turn.sin()),
            ]),
            &[],
        );
        let at = pole(&built.net, "power/node/2/0");
        let mut wires = Vec::new();
        // for each conductor, at the bend: its side of the model, per span
        let mut sides = Vec::new();
        for i in 0..built.net.spans.len() {
            let span = &built.net.spans[i];
            let first = built.net.poles[span.from.0].id == at.id;
            let conductors = span_conductors(&built.net, i).expect("conductors");
            sides.push(
                conductors
                    .iter()
                    .map(|c| {
                        let p = c[usize::from(!first)];
                        let (dx, dy) = (p[0] - at.at.0, p[2] - at.at.1);
                        // local z of the model
                        (dx * at.yaw.sin() + dy * at.yaw.cos()).round()
                    })
                    .collect::<Vec<_>>(),
            );
            wires.extend(
                conductors
                    .iter()
                    .enumerate()
                    .map(|(k, c)| (k / 2, [(c[0][0], c[0][2]), (c[1][0], c[1][2])])),
            );
        }
        // the two conductors of each row, of both spans, cross nowhere; the rows and the earth wire are at other
        // heights
        assert_eq!(wires.len(), 14);
        for (i, &(row, a)) in wires.iter().enumerate() {
            for &(other, b) in &wires[i + 1..] {
                assert!(
                    row != other || !cross(a, b),
                    "{degrees}: {a:?} crosses {b:?}"
                );
            }
        }
        // the spans run towards each other at this tower, so left of one is right of the other: the same arms
        // hold both
        for (a, b) in sides[0].iter().zip(&sides[1]) {
            assert!((a - b).abs() < 0.5, "{degrees}: {sides:?}");
        }
    }
}

#[test]
fn a_tower_is_dropped_up_to_300_m() {
    let blocked = |xs: &[f64], lot_x: (f64, f64)| {
        let world = World {
            surroundings: Surroundings {
                lines: Vec::new(),
                kept: vec![lot(lot_x.0, 470.0, lot_x.1, 530.0)],
            },
            ..World::flat()
        };
        world.build(&east(xs), &[])
    };
    // the neighbours of the blocked tower are 300 m apart: it goes
    let built = blocked(&[100.0, 250.0, 400.0, 550.0, 700.0], (345.0, 455.0));
    assert_eq!(xs(&built.net), [100.0, 250.0, 550.0, 700.0]);
    assert_eq!(built.net.spans.len(), 3);
    assert_eq!(built.report.dropped, 1);
    assert_eq!(count(&built, Rule::PowerLineInterrupted), 0);
    // 302 m apart: the line ends with a tower on both sides
    let built = blocked(&[100.0, 250.0, 401.0, 552.0, 700.0], (346.0, 456.0));
    assert_eq!(xs(&built.net), [100.0, 250.0, 552.0, 700.0]);
    assert_eq!(built.net.spans.len(), 2);
    assert_eq!(count(&built, Rule::PowerLineInterrupted), 1);
    all_towers(&built.net);
}

#[test]
fn a_tower_in_the_way_is_moved() {
    let world = World {
        surroundings: Surroundings {
            lines: Vec::new(),
            kept: vec![lot(390.0, 490.0, 410.0, 510.0)],
        },
        ..World::flat()
    };
    let built = world.build(&east(&[150.0, 400.0, 650.0]), &[]);
    assert_eq!(built.report.moved, 1);
    let at = pole(&built.net, "power/node/2/0").at;
    assert!(distance(at, (400.0, 500.0)) > 9.0, "{at:?}");
    // a metre plus half the base from the lot
    assert!(
        !(388.0 < at.0 && at.0 < 412.0 && 488.0 < at.1 && at.1 < 512.0),
        "{at:?}"
    );
}

#[test]
fn a_pole_does_not_stand_in_front_of_a_door() {
    let world = World {
        surroundings: Surroundings {
            lines: Vec::new(),
            kept: vec![front(390.0, 490.0, 410.0, 510.0)],
        },
        ..World::flat()
    };
    let built = world.build(&east(&[150.0, 400.0, 650.0]), &[]);
    assert_eq!(built.report.moved, 1, "{:?}", built.report);
    let at = pole(&built.net, "power/node/2/0").at;
    assert!(
        !(390.0..410.0).contains(&at.0) || !(490.0..510.0).contains(&at.1),
        "{at:?} stands in the front"
    );
}

#[test]
fn a_low_large_span_may_add_one_tower() {
    let world = World {
        heightmap: terrain(|x, _| 100.0 + ridge(x, 250.0, 8.0, 10.0, 20.0)),
        ..World::flat()
    };
    let built = world.build(&east(&[100.0, 400.0]), &[]);
    assert_eq!(built.report.added, 1, "{:?}", built.violations);
    assert_eq!(built.net.poles.len(), 3);
    all_towers(&built.net);
    assert_eq!(built.net.spans.len(), 2);
    assert!(built.net.spans.iter().all(|s| s.wired));
    let added = built
        .net
        .poles
        .iter()
        .find(|p| p.added)
        .expect("an added tower");
    assert_eq!(added.id.to_string(), "power/way/20/raised/1/1");
    // two crests that one tower cannot clear: no tower, no wires
    let world = World {
        heightmap: terrain(|x, _| {
            100.0 + ridge(x, 200.0, 10.0, 5.0, 15.0) + ridge(x, 300.0, 10.0, 5.0, 15.0)
        }),
        ..World::flat()
    };
    let built = world.build(&east(&[100.0, 400.0]), &[]);
    assert_eq!(built.report.added, 0);
    assert_eq!(built.report.spans_without_wires, 1);
    assert_eq!(count(&built, Rule::PowerSpanWithoutWires), 1);
    assert_eq!(built.wires, []);
}

/// A small line from node `first` through `places`, way `way`, to end at node `last`.
fn small_to(s: &mut Scene, way: i64, first: i64, places: &[(f64, f64)], last: i64) {
    let mut nodes: Vec<i64> = (first..)
        .zip(places)
        .map(|(id, &(x, y))| {
            s.node(id, x, y, "pole");
            id
        })
        .collect();
    nodes.push(last);
    s.way(way, "minor_line", &nodes);
}

#[test]
fn a_small_line_ends_beside_a_tower() {
    let mut s = east(&[200.0, 400.0, 600.0]);
    // the middle tower is node 2; a small line comes from the north
    small_to(&mut s, 30, 50, &[(400.0, 600.0)], 2);
    let built = World::flat().build(&s, &[]);
    let tower = pole(&built.net, "power/node/2/0");
    assert_eq!(tower.model, HV_TOWER.path);
    assert!(tower.joint);
    let end = pole(&built.net, "power/node/2/way/30/0");
    assert_eq!(end.model, WOOD5_END.path);
    assert!(
        (distance(end.at, (400.0, 500.0)) - 6.0).abs() < 0.01,
        "{:?}",
        end.at
    );
    // the large line runs through the one tower
    let towers = built
        .net
        .poles
        .iter()
        .filter(|p| p.model == HV_TOWER.path)
        .count();
    assert_eq!(towers, 3);
    assert_eq!(
        built
            .net
            .spans
            .iter()
            .filter(|s| s.class == LineClass::High)
            .count(),
        2
    );
}

/// Three large lines meet at node 1: two along the east, one to the north.
fn three() -> Scene {
    let mut s = Scene::default();
    s.node(1, 500.0, 500.0, "tower");
    for (way, id, x, y) in [
        (20, 2, 300.0, 500.0),
        (21, 3, 700.0, 500.0),
        (22, 4, 500.0, 700.0),
    ] {
        s.node(id, x, y, "tower");
        s.way(way, "line", &[id, 1]);
    }
    s
}

#[test]
fn three_large_lines_meet() {
    let built = World::flat().build(&three(), &[]);
    all_towers(&built.net);
    assert_eq!(built.net.poles.len(), 5);
    let shared = pole(&built.net, "power/node/1/0");
    assert!(shared.joint);
    assert!(distance(shared.at, (500.0, 500.0)) < 0.01);
    let third = pole(&built.net, "power/node/1/way/22/0");
    assert!(
        (distance(third.at, (500.0, 512.0))) < 0.01,
        "{:?}",
        third.at
    );
    assert_eq!(built.net.spans.len(), 3);
    // the third line is not wired to the tower of the other two
    let shared_index = built
        .net
        .poles
        .iter()
        .position(|p| p.id == shared.id)
        .expect("shared");
    assert_eq!(
        built
            .net
            .spans
            .iter()
            .filter(|s| s.from.0 == shared_index || s.to.0 == shared_index)
            .count(),
        2
    );
}

/// `lines` large lines, ways from 100 on, from 200 m around to one node `node` in the middle.
fn crowded(node: i64, lines: u32) -> Scene {
    let mut s = Scene::default();
    s.node(node, 500.0, 500.0, "tower");
    for k in 0..lines {
        let a = f64::from(k) * std::f64::consts::TAU / f64::from(lines);
        let far = i64::from(k) + 2;
        s.node(
            far,
            500.0 + 200.0 * a.cos(),
            500.0 + 200.0 * a.sin(),
            "tower",
        );
        s.way(i64::from(k) + 100, "line", &[node, far]);
    }
    s
}

#[test]
fn a_joint_of_very_many_large_lines_builds_the_first_ones() {
    let named = |from: i64, to: i64| {
        (from..to)
            .map(|w| w.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    // the node may come before or after the other ends in id order
    for node in [1, 1000] {
        for (lines, expected) in [
            (
                40,
                format!(
                    "8 power lines are not built here, as more than 32 ends of large lines meet: ways {}",
                    named(132, 140)
                ),
            ),
            (
                33,
                "1 power line is not built here, as more than 32 ends of large lines meet: way 132"
                    .to_string(),
            ),
            (
                100,
                format!(
                    "68 power lines are not built here, as more than 32 ends of large lines meet: ways {} and 48 more",
                    named(132, 152)
                ),
            ),
        ] {
            let built = World::flat().build(&crowded(node, lines), &[]);
            // 32 ends: the two of the through tower and 30 on towers of their own, each with its far tower
            assert_eq!(built.net.spans.len(), 32);
            let told: Vec<_> = built
                .violations
                .iter()
                .filter(|v| v.rule == Rule::PowerLineInterrupted)
                .collect();
            assert_eq!(told.len(), 1, "{told:?}");
            assert_eq!(told[0].message, expected);
            assert!(distance(told[0].at, (500.0, 500.0)) < 0.01, "{told:?}");
            assert_eq!(built.report.interruptions, 1);
        }
    }
}

/// Two towers put in place of two neighbouring small poles have no conductors for the small line.
#[test]
fn towers_in_place_of_small_poles_get_no_wires() {
    let mut s = Scene::default();
    for (id, x) in [(1, 200.0), (2, 270.0), (3, 340.0), (4, 410.0)] {
        s.node(id, x, 500.0, "pole");
    }
    s.way(30, "minor_line", &[1, 2, 3, 4]);
    let world = World::flat();
    let before = world.build(&s, &[]);
    let edits: Vec<PinnedEdit> = ["power/node/2/0", "power/node/3/0"]
        .iter()
        .map(|id| PinnedEdit {
            edit: Override::Replaced {
                model: HV_TOWER.path.to_string(),
            },
            ..deleted(pole(&before.net, id))
        })
        .collect();
    let built = world.build(&s, &edits);
    let wired: Vec<bool> = built.net.spans.iter().map(|s| s.wired).collect();
    assert_eq!(wired, [false, false, false]);
    assert_eq!(built.wires, []);
    assert_eq!(count(&built, Rule::PowerLineInterrupted), 2);
}

/// A large line from west to east through node 1 at (500, 500), and one line per `degrees` (from east) that ends
/// there, way 30 on.
fn side_lines(degrees: &[f64]) -> Scene {
    let mut s = Scene::default();
    s.node(1, 500.0, 500.0, "tower");
    for (way, id, x) in [(20, 2, 300.0), (21, 3, 700.0)] {
        s.node(id, x, 500.0, "tower");
        s.way(way, "line", &[id, 1]);
    }
    for (k, d) in (0..).zip(degrees) {
        let a = d.to_radians();
        s.node(
            10 + k,
            500.0 + 200.0 * a.cos(),
            500.0 + 200.0 * a.sin(),
            "tower",
        );
        s.way(30 + k, "line", &[10 + k, 1]);
    }
    s
}

/// The tower of its own that the line of `way` ends on beside the joint at node 1.
fn own_tower(net: &PowerNet, way: i64) -> &Pole {
    pole(net, &format!("power/node/1/way/{way}/0"))
}

/// How near the wires of other lines come to the box of `tower` in the plan, in metres (0 inside).
fn nearest_wire_m(net: &PowerNet, tower: &Pole, way: i64) -> f64 {
    let [half_x, _, half_z] = HV_TOWER.half_box_m;
    let (sin, cos) = tower.yaw.sin_cos();
    let mut nearest = f64::INFINITY;
    for i in 0..net.spans.len() {
        let span = net.spans.get(i).expect("a span");
        if !span.wired || span.way == way {
            continue;
        }
        for c in span_conductors(net, i).expect("conductors") {
            for k in 0..=4000 {
                let t = f64::from(k) / 4000.0;
                let dx = c[0][0] + t * (c[1][0] - c[0][0]) - tower.at.0;
                let dy = c[0][2] + t * (c[1][2] - c[0][2]) - tower.at.1;
                let out_x = ((dx * cos - dy * sin).abs() - half_x).max(0.0);
                let out_z = ((dx * sin + dy * cos).abs() - half_z).max(0.0);
                nearest = nearest.min(out_x.hypot(out_z));
            }
        }
    }
    nearest
}

/// Arm reach plus outermost conductor plus 1 m.
fn room_m() -> f64 {
    let outer = HV_TOWER
        .main
        .iter()
        .flat_map(|a| [a.front[2].abs(), a.back[2].abs()])
        .fold(0.0, f64::max);
    HV_TOWER.half_box_m[2] + outer + 1.0
}

/// The towers of the side lines stand `expected_m` from the joint, and every line is wired clear of them.
fn clear_of_the_wires(degrees: &[f64], expected_m: &[f64]) {
    let built = World::flat().build(&side_lines(degrees), &[]);
    assert_eq!(built.violations, [], "{degrees:?}");
    assert_eq!(built.net.spans.len(), 2 + degrees.len());
    assert!(built.net.spans.iter().all(|s| s.wired), "{degrees:?}");
    for (way, &expected) in (30..).zip(expected_m) {
        let tower = own_tower(&built.net, way);
        let from_joint = distance(tower.at, (500.0, 500.0));
        assert!(
            (from_joint - expected).abs() < 0.01,
            "{degrees:?}: {from_joint} instead of {expected}"
        );
        let nearest = nearest_wire_m(&built.net, tower, way);
        assert!(
            nearest >= 0.5,
            "{degrees:?}: a wire {nearest} m from way {way}"
        );
    }
}

#[test]
fn a_shallow_third_line_ends_clear_of_the_through_wires() {
    for degrees in [20.0_f64, -20.0, 160.0] {
        let expected = room_m() / 20.0_f64.to_radians().sin();
        assert!((expected - 18.4).abs() < 0.1, "{expected}");
        clear_of_the_wires(&[degrees], &[expected]);
    }
    for degrees in [90.0, 100.0, 35.0] {
        clear_of_the_wires(&[degrees], &[12.0]);
    }
}

#[test]
fn two_side_lines_close_to_each_other_stand_apart() {
    let expected = room_m() / 15.0_f64.to_radians().sin();
    clear_of_the_wires(&[60.0, 75.0], &[expected, expected]);
}

#[test]
fn a_very_shallow_third_line_stands_60_m_out() {
    use Rule::{PowerSpanWithoutWires as NoWires, PowerWireThroughTower as Through};
    // at 0 degrees the far towers of the two lines stand in each other's wires too
    for (degrees, expected) in [
        (4.0, vec![NoWires, Through]),
        (0.0, vec![NoWires, Through, Through]),
    ] {
        let built = World::flat().build(&side_lines(&[degrees]), &[]);
        let tower = own_tower(&built.net, 30);
        assert!((distance(tower.at, (500.0, 500.0)) - 60.0).abs() < 0.01);
        // no room: the third line loses its wires, and those of the through line run through its tower
        let rules: Vec<Rule> = built.violations.iter().map(|v| v.rule).collect();
        assert_eq!(rules, expected, "{degrees}: {:?}", built.violations);
        assert_eq!(
            built.violations[1].message,
            "The wires of the power line of way 21 run through the tower power/node/1/way/30/0 of way 30; move the tower or edit the line"
        );
        assert!(distance(built.violations[1].at, tower.at) < 0.01);
    }
}

/// The through line of [`side_lines`] and one side line, way 30, along `places` from the joint outward.
fn bent_side_line(places: &[(f64, f64)]) -> Scene {
    let mut s = side_lines(&[]);
    let mut nodes: Vec<i64> = (10..)
        .zip(places)
        .map(|(id, &(x, y))| {
            s.node(id, x, y, "tower");
            id
        })
        .collect();
    nodes.reverse();
    nodes.push(1);
    s.way(30, "line", &nodes);
    s
}

/// The side line of `places` is wired, clear of the other wires, without a finding, and its tower of its own stands
/// `expected_m` from the joint.
fn bent_side_line_is_clear(places: &[(f64, f64)], expected_m: f64) {
    let built = World::flat().build(&bent_side_line(places), &[]);
    assert_eq!(built.violations, [], "{places:?}");
    assert!(built.net.spans.iter().all(|s| s.wired), "{places:?}");
    let tower = own_tower(&built.net, 30);
    let from_joint = distance(tower.at, (500.0, 500.0));
    assert!(
        (from_joint - expected_m).abs() < 0.01,
        "{places:?}: {from_joint} instead of {expected_m}"
    );
    let nearest = nearest_wire_m(&built.net, tower, 30);
    assert!(nearest >= 0.5, "{places:?}: a wire {nearest} m away");
}

#[test]
fn a_side_line_that_bends_beside_the_joint_takes_the_distance_of_where_it_goes() {
    // towards (700, 530) from the joint: 8.5 degrees
    let expected = room_m() * 200.0_f64.hypot(30.0) / 30.0;
    for degrees in [40.0_f64, 60.0, 25.0, 20.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let bend = (500.0 + 11.0 * cos, 500.0 + 11.0 * sin);
        bent_side_line_is_clear(&[bend, (700.0, 530.0)], expected);
    }
    bent_side_line_is_clear(&[(508.4, 507.1), (700.0, 530.0)], expected);
}

#[test]
fn a_side_line_that_turns_away_after_a_shallow_start_stands_12_m_out() {
    let (sin, cos) = 5.0_f64.to_radians().sin_cos();
    bent_side_line_is_clear(
        &[(500.0 + 40.0 * cos, 500.0 + 40.0 * sin), (560.0, 700.0)],
        12.0,
    );
}

#[test]
fn a_side_line_with_no_site_far_enough_is_too_short() {
    let built = World::flat().build(&side_lines(&[]), &[]);
    let through = built.net.poles.len();
    let built = World::flat().build(&bent_side_line(&[(507.0, 502.5)]), &[]);
    assert_eq!(built.net.poles.len(), through);
    assert_eq!(count(&built, Rule::PowerLineInterrupted), 1);
}

fn through(built: &PowerBuilt) -> Vec<&str> {
    built
        .violations
        .iter()
        .filter(|v| v.rule == Rule::PowerWireThroughTower)
        .map(|v| v.message.as_str())
        .collect()
}

#[test]
fn wires_through_a_tower_are_told_of() {
    for degrees in [1.0, 4.5, 5.0] {
        let built = World::flat().build(&side_lines(&[degrees]), &[]);
        // the far towers stand close too at these angles; here the one beside the joint counts
        let told = through(&built)
            .into_iter()
            .filter(|m| m.contains("the tower power/node/1/way/30/0 of way 30"))
            .count();
        assert_eq!(told, 1, "{degrees}: {:?}", built.violations);
    }
}

#[test]
fn a_small_line_close_past_a_tower_is_told_of() {
    let mut s = east(&[200.0, 400.0]);
    s.node(50, 401.5, 440.0, "pole");
    s.node(51, 401.5, 560.0, "pole");
    s.way(30, "minor_line", &[50, 51]);
    let built = World::flat().build(&s, &[]);
    assert_eq!(
        through(&built),
        [
            "The wires of the power line of way 30 run through the tower power/node/2/0 of way 20; move the tower or edit the line"
        ],
        "{:?}",
        built.violations
    );
}

#[test]
fn parallel_large_lines_too_close_are_told_of() {
    let mut s = east(&[200.0, 400.0]);
    large(&mut s, 21, 10, &[(260.0, 503.0), (460.0, 503.0)]);
    let built = World::flat().build(&s, &[]);
    let told = through(&built);
    assert!(!told.is_empty(), "{:?}", built.violations);
    assert!(told.iter().all(|m| m.contains("way 2")), "{told:?}");
}

#[test]
fn an_ordinary_joint_crossing_or_bend_tells_of_no_tower() {
    let mut crossing = east(&[200.0, 500.0]);
    crossing.node(50, 350.0, 460.0, "pole");
    crossing.node(51, 350.0, 540.0, "pole");
    crossing.way(30, "minor_line", &[50, 51]);
    let scenes = [
        three(),
        side_lines(&[20.0]),
        side_lines(&[60.0, 75.0]),
        crossing,
        line_at(&[(300.0, 500.0), (500.0, 500.0), (400.0, 660.0)]),
    ];
    for scene in scenes {
        let built = World::flat().build(&scene, &[]);
        assert_eq!(through(&built), Vec::<&str>::new());
    }
}

#[test]
fn the_higher_voltage_stays_on_top() {
    let mut s = east(&[200.0, 500.0]);
    // a small line crosses under the middle of the span, where the large line hangs lowest
    s.node(50, 350.0, 460.0, "pole");
    s.node(51, 350.0, 540.0, "pole");
    s.way(30, "minor_line", &[50, 51]);
    let built = World::flat().build(&s, &[]);
    let wired = |class| {
        built
            .net
            .spans
            .iter()
            .filter(|s| s.class == class)
            .map(|s| s.wired)
            .collect::<Vec<_>>()
    };
    assert_eq!(wired(LineClass::High), [true]);
    assert_eq!(wired(LineClass::Minor), [false]);
    assert_eq!(count(&built, Rule::PowerSpanWithoutWires), 1);
    // also when the small span is the longer one: 80 m, from ground 3 m up, under a large span of 40 m
    let mut s = east(&[330.0, 370.0]);
    s.node(50, 350.0, 460.0, "pole");
    s.node(51, 350.0, 540.0, "pole");
    s.way(30, "minor_line", &[50, 51]);
    let world = World {
        heightmap: terrain(|_, y| {
            if (y - 500.0).abs() > 30.0 {
                103.0
            } else {
                100.0
            }
        }),
        ..World::flat()
    };
    let built = world.build(&s, &[]);
    let wired: Vec<(LineClass, bool)> =
        built.net.spans.iter().map(|s| (s.class, s.wired)).collect();
    assert_eq!(wired, [(LineClass::High, true), (LineClass::Minor, false)]);
}

#[test]
fn a_low_large_span_moves_a_tower_before_one_is_added() {
    let world = World {
        heightmap: terrain(|x, _| 100.0 + ridge(x, 250.0, 5.5, 5.0, 15.0)),
        ..World::flat()
    };
    let built = world.build(&east(&[150.0, 350.0, 550.0]), &[]);
    assert_eq!(
        (built.report.added, built.report.moved),
        (0, 1),
        "{:?}",
        built.violations
    );
    assert!(built.net.spans.iter().all(|s| s.wired));
}

#[test]
fn a_tower_between_spans_over_300_m_can_step_aside() {
    let world = World {
        surroundings: Surroundings {
            lines: Vec::new(),
            kept: vec![lot(431.0, 498.5, 433.0, 501.5)],
        },
        ..World::flat()
    };
    let built = world.build(&east(&[100.0, 432.0, 764.0]), &[]);
    assert_eq!(built.report.moved, 1, "{:?}", built.violations);
    assert_eq!(built.net.poles.len(), 3);
    assert_eq!(count(&built, Rule::PowerLineInterrupted), 0);
}

#[test]
fn no_two_towers_side_by_side_at_the_edge() {
    let size = frame().map_size_m();
    let mut s = Scene::default();
    s.node(1, size - 200.0, 100.0, "tower");
    s.node(2, size - 2.7, 100.0, "tower");
    s.node(3, size + 150.0, 100.0, "tower");
    s.way(20, "line", &[1, 2, 3]);
    let built = World::flat().build(&s, &[]);
    assert_eq!(built.net.poles.len(), 2);
    let a = built.net.poles[0].at;
    let b = built.net.poles[1].at;
    assert!(distance(a, b) > 100.0);
    // one tower only: the line is not built
    let mut s = Scene::default();
    s.node(1, size - 10.0, 100.0, "tower");
    s.node(2, size + 150.0, 100.0, "tower");
    s.way(20, "line", &[1, 2]);
    assert_eq!(World::flat().build(&s, &[]).net.poles, []);
}

fn deleted(p: &Pole) -> PinnedEdit {
    PinnedEdit {
        id: p.id.clone(),
        generated_model: p.model.clone(),
        generated_at: p.at,
        generated_yaw: p.yaw,
        edit: Override::Deleted,
    }
}

#[test]
fn a_deleted_tower_joins_its_neighbours() {
    let scene = east(&[100.0, 350.0, 600.0, 850.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let edit = deleted(pole(&before.net, "power/node/2/0"));
    let built = world.build(&scene, &[edit]);
    // 500 m, at any length, but then too low: built and told of
    assert_eq!(built.net.poles.len(), 3);
    assert_eq!(built.net.spans.len(), 2);
    assert!(built.net.spans.iter().all(|s| s.wired));
    assert_eq!(count(&built, Rule::PowerLineInterrupted), 0);
    let low: Vec<&str> = built
        .violations
        .iter()
        .filter(|v| v.rule == Rule::PowerWireLow)
        .map(|v| v.message.as_str())
        .collect();
    assert_eq!(low.len(), 1, "{:?}", built.violations);
    assert!(low[0].contains("an edited tower is why"), "{}", low[0]);
}

#[test]
fn a_tower_replaced_by_another_model_interrupts_the_line() {
    let scene = east(&[100.0, 350.0, 600.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let edits: Vec<PinnedEdit> = ["power/node/1/0", "power/node/2/0"]
        .iter()
        .map(|id| PinnedEdit {
            edit: Override::Replaced {
                model: WOOD5.path.to_string(),
            },
            ..deleted(pole(&before.net, id))
        })
        .collect();
    let built = world.build(&scene, &edits);
    assert!(built.net.spans.iter().all(|s| !s.wired));
    assert_eq!(built.wires, []);
    assert!(count(&built, Rule::PowerLineInterrupted) >= 1);
}

#[test]
fn the_strip_of_a_large_line_is_15_m() {
    let built = World::flat().build(&east(&[200.0, 400.0]), &[]);
    let mut around = Surroundings::default();
    power_surroundings(&mut around, &built.net);
    let strips: Vec<&KeptShape> = around
        .kept
        .iter()
        .filter(|s| s.kind == KeepKind::PowerLine)
        .collect();
    assert_eq!(strips.len(), 1);
    assert!((strips[0].trees_m - 15.0).abs() < 1e-9);
    assert_eq!(strips[0].crown_air_m, None);
    assert_eq!(strips[0].way, Some(20));
    // bushes keep a metre from the base of a tower, not from its middle
    let poles: Vec<&KeptShape> = around
        .kept
        .iter()
        .filter(|s| s.kind == KeepKind::PowerPole)
        .collect();
    assert_eq!(poles.len(), 2);
    for p in poles {
        assert!(matches!(p.outline, Outline::Strip { half_m, .. } if (half_m - 1.0).abs() < 1e-9));
    }
}

#[test]
fn the_result_does_not_depend_on_the_order_or_direction_of_the_ways() {
    let mut a = three();
    small_to(&mut a, 30, 50, &[(300.0, 300.0)], 2);
    large(
        &mut a,
        40,
        60,
        &[(200.0, 800.0), (500.0, 800.0), (800.0, 850.0)],
    );
    // and a third line at a shallow angle
    a.node(80, 700.0, 250.0, "tower");
    for (way, id, x, y) in [
        (60, 81, 550.0, 250.0),
        (61, 82, 850.0, 250.0),
        (62, 83, 840.0, 300.0),
    ] {
        a.node(id, x, y, "tower");
        a.way(way, "line", &[id, 80]);
    }
    // a lot under one tower and a ridge under one span, so that towers are moved and heights are fixed
    large(
        &mut a,
        50,
        70,
        &[(150.0, 150.0), (350.0, 150.0), (550.0, 150.0)],
    );
    let world = World {
        surroundings: Surroundings {
            lines: Vec::new(),
            kept: vec![
                lot(299.0, 499.0, 301.0, 501.0),
                lot(499.0, 798.0, 501.0, 802.0),
            ],
        },
        heightmap: terrain(|x, y| {
            100.0 + ridge(x, 250.0, 5.5, 5.0, 15.0) + 0.5 * (x / 40.0).sin() * (y / 55.0).cos()
        }),
        ..World::flat()
    };
    let mut b = a.clone();
    for way in b.0.ways.values_mut() {
        way.nodes.reverse();
    }
    let built = world.build(&a, &[]);
    assert!(built.report.moved >= 2, "{:?}", built.report);
    let third = pole(&built.net, "power/node/80/way/62/0");
    assert!(distance(third.at, (700.0, 250.0)) > 15.0, "{:?}", third.at);
    assert_eq!(built, world.build(&b, &[]));
}
