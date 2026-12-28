// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of poles, the wires of the net, the findings and the report of the power line stage.

#![expect(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers index slices of known length and fail loudly"
)]

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{ObjectId, Override, PinnedEdit};
use naves_core::power::clearance::DeckSurface;
use naves_core::power::models::HV_TOWER;
use naves_core::power::poles::{Arm, Pole, PoleGround, PowerNet};
use naves_core::power::wires::{WIRE, WIRE_MAIN, WirePiece, net_wires, span_conductors};
use naves_core::power::{PowerBuilt, PowerInput, PowerReport, build};
use naves_core::project::Project;
use naves_core::surround::{KeepKind, KeptShape, Outline, Surroundings};
use naves_core::validate::Rule;
use naves_formats::osm::{Node, OsmData, Way};

const WOOD5: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d";
const WOOD5_END: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_end.p3d";
const WOOD5_J: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_j.p3d";

fn frame() -> MapGeo {
    MapGeo::new(&Project::new("P", 47.55, 12.975, 2000.0)).expect("a frame")
}

#[derive(Default, Clone)]
struct Scene(OsmData);

impl Scene {
    fn node(&mut self, id: i64, x: f64, y: f64, power: &str) {
        let (lat, lon) = frame().to_geo(x, y).expect("a place");
        let tags = [("power".to_string(), power.to_string())].into();
        self.0.nodes.insert(id, Node { id, lat, lon, tags });
    }

    fn pole(&mut self, id: i64, x: f64, y: f64) {
        self.node(id, x, y, "pole");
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

    fn minor(&mut self, id: i64, nodes: &[i64]) {
        self.way(id, "minor_line", nodes);
    }
}

/// Mapped poles of one small line, as way 10, with node ids from 1.
fn straight(places: &[(f64, f64)]) -> Scene {
    let mut s = Scene::default();
    let nodes: Vec<i64> = (1_i64..)
        .zip(places)
        .map(|(i, &(x, y))| {
            s.pole(i, x, y);
            i
        })
        .collect();
    s.minor(10, &nodes);
    s
}

fn line(xs: &[f64]) -> Scene {
    straight(&xs.iter().map(|&x| (x, 500.0)).collect::<Vec<_>>())
}

/// Three lines that meet at node 1.
fn star() -> Scene {
    let mut s = Scene::default();
    s.pole(1, 300.0, 300.0);
    s.pole(2, 240.0, 300.0);
    s.pole(3, 360.0, 300.0);
    s.pole(4, 300.0, 360.0);
    s.pole(5, 180.0, 300.0);
    s.minor(10, &[5, 2, 1]);
    s.minor(11, &[1, 3]);
    s.minor(12, &[1, 4]);
    s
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

fn flat() -> Heightmap {
    terrain(|_, _| 100.0)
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
            heightmap: flat(),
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
            placed: &self.surroundings,
            decks: &self.decks,
            roofs: &self.roofs,
            edits,
        })
    }
}

fn pole<'a>(net: &'a PowerNet, id: &str) -> &'a Pole {
    net.poles
        .iter()
        .find(|p| p.id.to_string() == id)
        .unwrap_or_else(|| panic!("no pole {id} in {net:#?}"))
}

fn has(net: &PowerNet, id: &str) -> bool {
    net.poles.iter().any(|p| p.id.to_string() == id)
}

fn edit_of(p: &Pole, edit: Override) -> PinnedEdit {
    PinnedEdit {
        id: p.id.clone(),
        generated_model: p.model.clone(),
        generated_at: p.at,
        generated_yaw: p.yaw,
        edit,
    }
}

fn moved(p: &Pole, to: (f64, f64)) -> PinnedEdit {
    edit_of(
        p,
        Override::Moved {
            x: to.0,
            y: to.1,
            yaw: p.yaw,
        },
    )
}

fn turned(p: &Pole, yaw: f64) -> PinnedEdit {
    edit_of(
        p,
        Override::Moved {
            x: p.at.0,
            y: p.at.1,
            yaw,
        },
    )
}

fn deleted(p: &Pole) -> PinnedEdit {
    edit_of(p, Override::Deleted)
}

fn replaced(p: &Pole, model: &str) -> PinnedEdit {
    edit_of(
        p,
        Override::Replaced {
            model: model.to_string(),
        },
    )
}

fn count(built: &PowerBuilt, rule: Rule) -> usize {
    built.violations.iter().filter(|v| v.rule == rule).count()
}

fn message(built: &PowerBuilt, rule: Rule) -> &str {
    &built
        .violations
        .iter()
        .find(|v| v.rule == rule)
        .unwrap_or_else(|| panic!("no {rule:?} in {:#?}", built.violations))
        .message
}

fn joins(net: &PowerNet, a: &str, b: &str) -> bool {
    net.spans.iter().any(|s| {
        let ends = [
            net.poles[s.from.0].id.to_string(),
            net.poles[s.to.0].id.to_string(),
        ];
        ends.contains(&a.to_string()) && ends.contains(&b.to_string())
    })
}

/// The ends of a wire piece in the world: the model's points (0, 0.41, -25) and (0, 0.41, 25).
fn ends(piece: &WirePiece) -> [[f64; 3]; 2] {
    let t = piece.transform.map(f64::from);
    let at = |z: f64| std::array::from_fn(|i| t[9 + i] + 0.41 * t[3 + i] + z * t[6 + i]);
    [at(-25.0), at(25.0)]
}

fn dist(p: [f64; 3], q: [f64; 3]) -> f64 {
    (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f64>().sqrt()
}

/// Every wired span has its three pieces, in the order of the spans, from attachment point to attachment point.
fn wires_fit(built: &PowerBuilt) {
    assert_eq!(built.wires, net_wires(&built.net));
    let mut pieces = built.wires.chunks(3);
    for (i, span) in built.net.spans.iter().enumerate() {
        if !span.wired {
            continue;
        }
        let chunk = pieces.next().expect("three pieces for a wired span");
        let points = span_conductors(&built.net, i).expect("conductors");
        for (piece, [a, b]) in chunk.iter().zip(points) {
            let [from, to] = ends(piece);
            assert!(dist(from, a) < 0.05 && dist(to, b) < 0.05, "span {i}");
        }
        let models: Vec<_> = chunk.iter().map(|p| p.model).collect();
        assert_eq!(models, [WIRE, WIRE_MAIN, WIRE], "span {i}");
    }
    assert_eq!(pieces.next(), None);
}

/// No two conductors of one span cross on the map.
fn uncrossed(net: &PowerNet) {
    let side = |a: [f64; 3], b: [f64; 3], p: [f64; 3]| {
        (b[0] - a[0]) * (p[2] - a[2]) - (b[2] - a[2]) * (p[0] - a[0])
    };
    for i in 0..net.spans.len() {
        let wires = span_conductors(net, i).expect("conductors");
        for (j, k) in [(0, 1), (0, 2), (1, 2)] {
            let ([a, b], [p, q]) = (wires[j], wires[k]);
            assert!(
                !(side(a, b, p) * side(a, b, q) < 0.0 && side(p, q, a) * side(p, q, b) < 0.0),
                "span {i}: conductors {j} and {k} cross in {net:#?}"
            );
        }
    }
}

#[test]
fn every_span_has_three_wires_and_one_on_the_map() {
    let built = World::flat().build(&line(&[100.0, 160.0, 220.0, 280.0]), &[]);
    assert_eq!(built.net.spans.len(), 3);
    assert_eq!(built.wires.len(), 9);
    wires_fit(&built);
}

#[test]
fn conductors_do_not_cross() {
    let world = World::flat();
    let bend = straight(&[(100.0, 100.0), (160.0, 100.0), (190.0, 152.0)]);
    let mut towards = Scene::default();
    towards.pole(1, 100.0, 100.0);
    towards.pole(2, 160.0, 100.0);
    towards.pole(3, 220.0, 100.0);
    towards.minor(10, &[1, 2]);
    towards.minor(11, &[3, 2]);
    for scene in [line(&[100.0, 160.0, 220.0]), bend, star(), towards] {
        let built = world.build(&scene, &[]);
        assert_ne!(built.wires, []);
        uncrossed(&built.net);
        wires_fit(&built);
    }
}

#[test]
fn a_moved_pole_takes_its_wires_along() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[moved(p, (160.0, 520.0))]);
    let p = pole(&after.net, "power/node/2/0");
    assert!(p.moved && (p.at.1 - 520.0).abs() < 1e-9, "{p:?}");
    assert_ne!(before.wires, after.wires);
    assert!(after.net.spans.iter().all(|s| s.wired));
    wires_fit(&after);
    assert_eq!(after.edited.applied, std::slice::from_ref(&p.id));
    assert_eq!(after.edited.orphans, []);
}

#[test]
fn a_moved_pole_takes_its_foot_and_keeps_the_rule_of_its_heading() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World {
        heightmap: terrain(|_, y| 100.0 + (y - 500.0).max(0.0) * 0.1),
        ..World::flat()
    };
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/3/0");
    let after = world.build(&scene, &[moved(p, (160.0, 560.0))]);
    let p = pole(&after.net, "power/node/3/0");
    assert!((p.foot_m - 106.0).abs() < 0.1, "{p:?}");
    // an end pole faces its one neighbour, which now is south of it
    assert!(p.yaw.cos() < -0.999, "{p:?}");
    let other = pole(&after.net, "power/node/2/0");
    assert_eq!(other.at, pole(&before.net, "power/node/2/0").at);
    assert!(
        (other.yaw - std::f64::consts::FRAC_PI_4).abs() < 1e-3,
        "{other:?}"
    );
}

#[test]
fn an_edit_that_only_turns_moves_nothing() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    // made when the pole stood elsewhere: the build's place counts
    let mut edit = turned(p, p.yaw + 0.5);
    edit.generated_at = (165.0, 505.0);
    edit.edit = Override::Moved {
        x: 165.0,
        y: 505.0,
        yaw: p.yaw + 0.5,
    };
    let after = world.build(&scene, &[edit]);
    let q = pole(&after.net, "power/node/2/0");
    assert_eq!(q.at, p.at);
    assert!(!q.moved && (q.yaw - p.yaw - 0.5).abs() < 1e-9, "{q:?}");
    for (a, b) in before.net.poles.iter().zip(&after.net.poles) {
        assert!(a.id == b.id && a.at == b.at && a.model == b.model);
    }
    wires_fit(&after);
}

#[test]
fn a_deleted_pole_joins_its_neighbours() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let after = world.build(&scene, &[deleted(pole(&before.net, "power/node/2/0"))]);
    assert_eq!((after.net.poles.len(), after.net.spans.len()), (2, 1));
    assert!(joins(&after.net, "power/node/1/0", "power/node/3/0"));
    assert!(after.net.spans[0].wired);
    assert_eq!(after.wires.len(), 3);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 0);
    wires_fit(&after);
}

#[test]
fn a_deleted_pole_leaves_a_gap_when_too_far() {
    let scene = line(&[100.0, 180.0, 260.0, 340.0, 420.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let after = world.build(&scene, &[deleted(pole(&before.net, "power/node/3/0"))]);
    assert_eq!((after.net.poles.len(), after.net.spans.len()), (4, 2));
    assert!(!joins(&after.net, "power/node/2/0", "power/node/4/0"));
    assert_eq!(pole(&after.net, "power/node/2/0").model, WOOD5_END);
    assert_eq!(pole(&after.net, "power/node/4/0").model, WOOD5_END);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 1);
    assert_eq!(after.report.interruptions, 1);
    let at = after.violations[0].at;
    assert!((at.0 - 260.0).abs() < 0.01, "{at:?}");
    wires_fit(&after);
}

#[test]
fn two_deletions_side_by_side_are_one_gap() {
    let scene = line(&[100.0, 140.0, 180.0, 220.0, 260.0, 300.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let of = |n: &str| deleted(pole(&before.net, n));
    // 120 m: joined
    let after = world.build(&scene, &[of("power/node/3/0"), of("power/node/4/0")]);
    assert!(joins(&after.net, "power/node/2/0", "power/node/5/0"));
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 0);
    assert_eq!(after.net.spans.len(), 3);
    // 160 m: one gap, one finding
    let after = world.build(
        &scene,
        &[
            of("power/node/2/0"),
            of("power/node/3/0"),
            of("power/node/4/0"),
        ],
    );
    assert_eq!(after.net.spans.len(), 1);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 1);
    wires_fit(&after);
}

#[test]
fn a_deleted_end_takes_its_span() {
    let scene = line(&[100.0, 160.0, 220.0, 280.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let of = |n: &str| deleted(pole(&before.net, n));
    let after = world.build(&scene, &[of("power/node/1/0")]);
    assert_eq!((after.net.poles.len(), after.net.spans.len()), (3, 2));
    assert_eq!(pole(&after.net, "power/node/2/0").model, WOOD5_END);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 0);
    // the end and the pole beside it
    let after = world.build(&scene, &[of("power/node/1/0"), of("power/node/2/0")]);
    assert_eq!((after.net.poles.len(), after.net.spans.len()), (2, 1));
    assert_eq!(pole(&after.net, "power/node/3/0").model, WOOD5_END);
    assert_eq!(after.violations, []);
    wires_fit(&after);
}

#[test]
fn an_edited_neighbour_of_a_gap_keeps_its_model() {
    let scene = line(&[100.0, 180.0, 260.0, 340.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(
        &scene,
        &[turned(p, 1.0), deleted(pole(&before.net, "power/node/3/0"))],
    );
    let p = pole(&after.net, "power/node/2/0");
    assert!(p.model == WOOD5 && (p.yaw - 1.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn a_ring_may_lose_poles() {
    let mut s = Scene::default();
    s.pole(1, 100.0, 100.0);
    s.pole(2, 150.0, 100.0);
    s.pole(3, 150.0, 150.0);
    s.pole(4, 100.0, 150.0);
    s.minor(10, &[1, 2, 3, 4, 1]);
    let world = World::flat();
    let before = world.build(&s, &[]);
    assert_eq!(before.net.spans.len(), 4);
    let of = |n: &str| deleted(pole(&before.net, n));
    let after = world.build(&s, &[of("power/node/2/0")]);
    assert_eq!(after.net.spans.len(), 3);
    wires_fit(&after);
    // three poles left of which one more goes: no second span between the two
    let after = world.build(&s, &[of("power/node/2/0"), of("power/node/4/0")]);
    assert_eq!(after.net.spans.len(), 1, "{:#?}", after.net);
    let all: Vec<_> = (1..=4).map(|n| of(&format!("power/node/{n}/0"))).collect();
    let after = world.build(&s, &all);
    assert_eq!((after.net.poles.len(), after.net.spans.len()), (0, 0));
    assert_eq!(after.edited.applied.len(), 4);
}

#[test]
fn a_deleted_joint_interrupts_every_line() {
    let world = World::flat();
    let before = world.build(&star(), &[]);
    let joint = before.net.poles.iter().find(|p| p.joint).expect("a joint");
    assert_eq!(joint.model, WOOD5_J);
    let after = world.build(&star(), &[deleted(joint)]);
    assert_eq!(after.net.spans.len(), 1, "{:#?}", after.net);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 1);
    assert_eq!(pole(&after.net, "power/node/2/0").model, WOOD5_END);
    wires_fit(&after);
}

#[test]
fn a_moved_joint_takes_its_wires_and_its_heading_along() {
    let world = World::flat();
    let before = world.build(&star(), &[]);
    let joint = before.net.poles.iter().find(|p| p.joint).expect("a joint");
    let after = world.build(&star(), &[moved(joint, (300.0, 280.0))]);
    let now = pole(&after.net, &joint.id.to_string());
    assert!((now.at.1 - 280.0).abs() < 1e-9 && now.model == WOOD5_J);
    assert!(after.net.spans.iter().all(|s| s.wired));
    wires_fit(&after);
    uncrossed(&after.net);
}

#[test]
fn a_joint_replaced_by_a_plain_pole_keeps_the_pair() {
    let world = World::flat();
    let before = world.build(&star(), &[]);
    let joint = before.net.poles.iter().find(|p| p.joint).expect("a joint");
    let after = world.build(&star(), &[replaced(joint, WOOD5)]);
    let now = pole(&after.net, &joint.id.to_string());
    // along the pair, so that the through line hangs on the crossbar; the third line cannot
    assert!(now.yaw.sin().abs() > 0.999, "{now:?}");
    let unwired: Vec<_> = after.net.spans.iter().filter(|s| !s.wired).collect();
    assert_eq!(unwired.len(), 1, "{:#?}", after.net);
    assert_eq!(count(&after, Rule::PowerSpanWithoutWires), 1);
    assert_eq!(after.report.spans_without_wires, 1);
    wires_fit(&after);
}

#[test]
fn an_edit_follows_a_change_of_the_model() {
    let world = World::flat();
    let longer = world.build(&line(&[100.0, 160.0, 220.0]), &[]);
    let p = pole(&longer.net, "power/node/2/0");
    assert_eq!(p.model, WOOD5);
    let edit = moved(p, (160.0, 505.0));
    let after = world.build(&line(&[100.0, 160.0]), &[edit]);
    let p = pole(&after.net, "power/node/2/0");
    assert_eq!(p.model, WOOD5_END);
    assert!(p.moved && (p.at.1 - 505.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn a_replaced_pole_of_the_table_keeps_its_wires() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let given = "DZ/structures_bliss/industrial/power/Power_Pole_Wood4_A.p3d";
    let after = world.build(&scene, &[replaced(p, given)]);
    let q = pole(&after.net, "power/node/2/0");
    assert_eq!((q.model.as_str(), q.at, q.yaw), (given, p.at, p.yaw));
    assert!(after.net.spans.iter().all(|s| s.wired));
    wires_fit(&after);
}

#[test]
fn an_unknown_model_interrupts_the_line() {
    let scene = line(&[100.0, 160.0, 220.0, 280.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[replaced(p, "dz\\x\\a.p3d")]);
    assert_eq!(pole(&after.net, "power/node/2/0").model, "dz\\x\\a.p3d");
    let wired: Vec<bool> = after.net.spans.iter().map(|s| s.wired).collect();
    assert_eq!(wired, [false, false, true]);
    assert_eq!(after.wires.len(), 3);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 1);
    assert_eq!(count(&after, Rule::PowerSpanWithoutWires), 0);
    assert_eq!(after.report.spans_without_wires, 2);
}

#[test]
fn a_tower_in_place_of_a_small_pole_interrupts_the_line() {
    let scene = line(&[100.0, 160.0, 220.0, 280.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[replaced(p, HV_TOWER.path)]);
    let tower = pole(&after.net, "power/node/2/0");
    // its x axis, not its z axis, runs along the line
    assert!((tower.yaw.sin().abs()) < 1e-9, "{tower:?}");
    let wired: Vec<bool> = after.net.spans.iter().map(|s| s.wired).collect();
    assert_eq!(wired, [false, false, true]);
    assert_eq!(after.wires.len(), 3);
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 1);
    assert_eq!(count(&after, Rule::PowerSpanWithoutWires), 0);
}

/// A hill of 6 m around (140, 560).
fn hill() -> World {
    World {
        heightmap: terrain(|x, y| {
            if (x - 140.0).abs() < 8.0 && (y - 560.0).abs() < 8.0 {
                106.0
            } else {
                100.0
            }
        }),
        ..World::flat()
    }
}

#[test]
fn a_low_wire_after_an_edit_is_built_and_reported() {
    let scene = line(&[100.0, 180.0]);
    let world = hill();
    let before = world.build(&scene, &[]);
    assert_eq!(before.violations, []);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[moved(p, (180.0, 620.0))]);
    assert!(after.net.spans[0].wired);
    assert_eq!(after.wires.len(), 3);
    assert_eq!(count(&after, Rule::PowerWireLow), 1);
    let text = message(&after, Rule::PowerWireLow);
    assert!(
        text.starts_with("The wires hang ")
            && text.ends_with("m over the ground, 5 m are needed; an edited pole is why"),
        "{text}"
    );
    let at = after.violations[0].at;
    assert!((at.1 - 560.0).abs() < 15.0, "{at:?}");
}

#[test]
fn a_move_past_126_m_is_built_and_reported() {
    let scene = line(&[100.0, 180.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[moved(p, (250.0, 500.0))]);
    assert!(after.net.spans[0].wired);
    assert_eq!(count(&after, Rule::PowerWireLow), 1);
    assert!(message(&after, Rule::PowerWireLow).contains("150.0 m"));
}

#[test]
fn a_move_that_brings_two_lines_together_is_reported() {
    let mut s = line(&[100.0, 180.0]);
    s.pole(21, 140.0, 540.0);
    s.pole(22, 140.0, 600.0);
    s.minor(20, &[21, 22]);
    let world = World::flat();
    let before = world.build(&s, &[]);
    assert_eq!(before.violations, []);
    let p = pole(&before.net, "power/node/21/0");
    let after = world.build(&s, &[moved(p, (140.0, 480.0))]);
    assert_eq!(count(&after, Rule::PowerWireLow), 1);
    assert!(message(&after, Rule::PowerWireLow).contains("another power line"));
}

#[test]
fn a_wire_over_a_placed_model_is_only_reported() {
    let shape = KeptShape {
        kind: KeepKind::PlacedModel,
        outline: Outline::Ring {
            outer: vec![
                (120.0, 495.0),
                (140.0, 495.0),
                (140.0, 505.0),
                (120.0, 505.0),
            ],
            holes: Vec::new(),
        },
        trees_m: 2.0,
        bushes_m: 1.0,
        way: None,
        crown_air_m: None,
    };
    let world = World {
        surroundings: Surroundings {
            lines: Vec::new(),
            kept: vec![shape],
        },
        ..World::flat()
    };
    let built = world.build(&line(&[100.0, 180.0]), &[]);
    assert_eq!(built.net.spans.len(), 1);
    assert!(built.net.spans[0].wired);
    assert_eq!(built.violations.len(), 1, "{:#?}", built.violations);
    assert_eq!(built.violations[0].rule, Rule::PowerWireLow);
    assert_eq!(
        built.violations[0].message,
        "The wires pass over a placed model, 7.9 m above the ground; check that they clear it"
    );
    let at = built.violations[0].at;
    assert!((120.0..=140.0).contains(&at.0), "{at:?}");
}

#[test]
fn a_span_without_wires_is_reported() {
    let deck = DeckSurface {
        outline: vec![
            (120.0, 480.0),
            (150.0, 480.0),
            (150.0, 520.0),
            (120.0, 520.0),
        ],
        height_m: 108.0,
    };
    let world = World {
        decks: vec![deck],
        ..World::flat()
    };
    let built = world.build(&line(&[100.0, 180.0]), &[]);
    assert_eq!(built.wires, []);
    assert_eq!(count(&built, Rule::PowerSpanWithoutWires), 1);
    let at = built.violations[0].at;
    assert!((at.0 - 140.0).hypot(at.1 - 500.0) < 0.01, "{at:?}");
}

#[test]
fn an_edit_moves_no_other_pole() {
    let scene = line(&[100.0, 160.0, 220.0, 280.0, 340.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let of = |n: &str| pole(&before.net, n);
    let after = world.build(
        &scene,
        &[
            moved(of("power/node/3/0"), (220.0, 530.0)),
            deleted(of("power/node/4/0")),
        ],
    );
    for p in &after.net.poles {
        if p.id.to_string() != "power/node/3/0" {
            assert_eq!(p.at, pole(&before.net, &p.id.to_string()).at);
        }
    }
}

#[test]
fn an_orphaned_edit_makes_no_pole() {
    let scene = line(&[100.0, 160.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let mut gone = moved(&before.net.poles[0], (300.0, 300.0));
    gone.id.feature = "node/99".to_string();
    let mut removal = deleted(&before.net.poles[0]);
    removal.id.feature = "node/98".to_string();
    let mut other = moved(&before.net.poles[0], (300.0, 300.0));
    other.id = ObjectId {
        preset: "forest".to_string(),
        feature: "node/1".to_string(),
        slot: 0,
    };
    let after = world.build(&scene, &[gone.clone(), removal, other]);
    assert_eq!(after.net, before.net);
    assert_eq!(after.edited.applied, []);
    assert_eq!(after.edited.orphans.len(), 1);
    assert_eq!(after.edited.orphans[0].id, gone.id);
    assert_eq!(after.edited.orphans[0].at, (300.0, 300.0));
}

#[test]
fn an_edit_to_nowhere_is_not_applied() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    for to in [(-5.0, 500.0), (1.0e12, 500.0), (f64::NAN, 500.0)] {
        let after = world.build(&scene, &[moved(p, to)]);
        assert_eq!(after.net, before.net, "{to:?}");
        assert_eq!(after.edited.orphans.len(), 1);
        assert_eq!(after.edited.applied, []);
    }
    let after = world.build(&scene, &[turned(p, f64::INFINITY)]);
    assert_eq!(after.net, before.net);
}

#[test]
fn an_added_pole_can_be_edited() {
    let scene = line(&[100.0, 270.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let added = before
        .net
        .poles
        .iter()
        .find(|p| p.added)
        .expect("an added pole");
    let after = world.build(&scene, &[deleted(added)]);
    assert!(!has(&after.net, &added.id.to_string()));
    assert_eq!(count(&after, Rule::PowerLineInterrupted), 1);
}

#[test]
fn the_order_of_the_edits_does_not_matter() {
    let scene = line(&[100.0, 140.0, 180.0, 220.0, 260.0, 300.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let of = |n: &str| pole(&before.net, n);
    let mut edits = vec![
        moved(of("power/node/2/0"), (140.0, 520.0)),
        deleted(of("power/node/3/0")),
        deleted(of("power/node/4/0")),
        turned(of("power/node/5/0"), 0.3),
        replaced(of("power/node/6/0"), WOOD5),
    ];
    let first = world.build(&scene, &edits);
    for _ in 0..edits.len() {
        edits.rotate_left(1);
        assert_eq!(world.build(&scene, &edits), first);
    }
    edits.reverse();
    assert_eq!(world.build(&scene, &edits), first);
    wires_fit(&first);
}

#[test]
fn the_edge_of_the_map_is_no_end() {
    let size = frame().map_size_m();
    let built = World::flat().build(&line(&[size - 60.0, size + 60.0]), &[]);
    let edge = built
        .net
        .poles
        .iter()
        .find(|p| p.id.feature.contains("/edge/"))
        .expect("an edge pole");
    assert_eq!(edge.model, WOOD5);
}

#[test]
fn no_lines_give_an_empty_result() {
    let built = World::flat().build(&Scene::default(), &[]);
    assert_eq!(built.net, PowerNet::default());
    assert_eq!(built.wires, []);
    assert_eq!(built.violations, []);
    assert_eq!(built.report, PowerReport::default());
}

#[test]
fn the_report_counts() {
    let mut s = line(&[100.0, 270.0, 340.0]);
    s.node(21, 100.0, 100.0, "tower");
    s.node(22, 300.0, 100.0, "tower");
    s.way(20, "line", &[21, 22]);
    let built = World::flat().build(&s, &[]);
    assert_eq!(
        built.report,
        PowerReport {
            length_m: built.report.length_m,
            poles: 6,
            added: 1,
            moved: 0,
            dropped: 0,
            // three of each small span, two pieces of seven of the large one
            wires: 23,
            spans_without_wires: 0,
            interruptions: 0,
        }
    );
    assert!((built.report.length_m - 440.0).abs() < 0.01);
}

#[test]
fn a_pole_moved_onto_its_neighbour_leaves_a_span_without_wires() {
    let scene = line(&[100.0, 160.0, 220.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let onto = pole(&before.net, "power/node/1/0").at;
    let after = world.build(&scene, &[moved(p, onto)]);
    assert_eq!(after.wires.len(), 3);
    assert_eq!(count(&after, Rule::PowerSpanWithoutWires), 1);
    wires_fit(&after);
}

/// The lines on the lower arm of every joint pole hang on the side they leave to.
fn arms_point_to_their_lines(net: &PowerNet) {
    for (n, p) in net
        .poles
        .iter()
        .enumerate()
        .filter(|(_, p)| p.model == WOOD5_J)
    {
        // how far across the pole the neighbour on each lower arm lies, towards the +x side
        let mut across = [None, None];
        for span in &net.spans {
            for ((here, arm), (there, _)) in [(span.from, span.to), (span.to, span.from)] {
                if here != n || arm == Arm::Main {
                    continue;
                }
                let to = net.poles[there].at;
                let (dx, dy) = (to.0 - p.at.0, to.1 - p.at.1);
                let x = (dx * p.yaw.cos() - dy * p.yaw.sin()) / dx.hypot(dy);
                across[usize::from(arm == Arm::LowerMinus)] = Some(x);
            }
        }
        let [plus, minus] = across.map(|a: Option<f64>| a.unwrap_or(0.0));
        assert!(plus >= minus - 1e-9, "{across:?} in {net:#?}");
    }
}

#[test]
fn a_joint_whose_third_line_changes_sides_keeps_its_lines_on_their_arms() {
    let world = World::flat();
    let before = world.build(&star(), &[]);
    arms_point_to_their_lines(&before.net);
    let end = pole(&before.net, "power/node/4/0");
    let after = world.build(&star(), &[moved(end, (300.0, 250.0))]);
    let joint = after.net.poles.iter().find(|p| p.joint).expect("a joint");
    assert!(joint.yaw.cos() < -0.99, "{joint:?}");
    arms_point_to_their_lines(&after.net);
    wires_fit(&after);
    uncrossed(&after.net);
}

#[test]
fn a_joint_turned_round_keeps_its_lines_on_their_arms() {
    let world = World::flat();
    let before = world.build(&star(), &[]);
    let joint = before.net.poles.iter().find(|p| p.joint).expect("a joint");
    let edit = turned(joint, joint.yaw + std::f64::consts::PI);
    let after = world.build(&star(), &[edit]);
    arms_point_to_their_lines(&after.net);
    wires_fit(&after);
}

#[test]
fn a_neighbour_moved_across_the_joint_changes_arms() {
    let world = World::flat();
    let mut bent = star();
    bent.pole(3, 360.0, 320.0);
    let before = world.build(&bent, &[]);
    // the western neighbour goes to the east, farther that way than the eastern one
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&bent, &[moved(p, (360.0, 290.0))]);
    arms_point_to_their_lines(&after.net);
    wires_fit(&after);
}

#[test]
fn the_one_line_left_on_a_lower_arm_takes_the_nearer_arm() {
    let world = World::flat();
    let before = world.build(&star(), &[]);
    let of = |n: &str| pole(&before.net, n);
    let gone = deleted(of("power/node/3/0"));
    let after = world.build(
        &star(),
        &[gone, moved(of("power/node/2/0"), (360.0, 300.0))],
    );
    arms_point_to_their_lines(&after.net);
    wires_fit(&after);
}

/// A pole keeps what the user set; one that was only replaced or moved goes on facing its lines.
#[test]
fn edited_neighbours_go_on_facing_their_lines() {
    let scene = line(&[100.0, 160.0, 220.0, 280.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let of = |n: &str| pole(&before.net, n);
    let bent = (220.0, 560.0);
    let after = world.build(
        &scene,
        &[
            replaced(of("power/node/2/0"), WOOD5),
            moved(of("power/node/3/0"), bent),
        ],
    );
    let two = pole(&after.net, "power/node/2/0");
    assert!((two.yaw - 67.5_f64.to_radians()).abs() < 0.01, "{two:?}");
    // both moved: each faces where the other now is
    let after = world.build(
        &scene,
        &[
            moved(of("power/node/2/0"), (160.0, 530.0)),
            moved(of("power/node/3/0"), bent),
        ],
    );
    let two = pole(&after.net, "power/node/2/0");
    assert!(
        (two.yaw - of("power/node/2/0").yaw).abs() > 0.3 && two.at == (160.0, 530.0),
        "{two:?}"
    );
}

#[test]
fn a_length_is_rounded_up() {
    let scene = line(&[100.0, 180.0]);
    let world = World::flat();
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[moved(p, (226.25, 500.0))]);
    assert_eq!(
        message(&after, Rule::PowerWireLow),
        "The wires span 126.3 m, more than the 126 m of the official maps; an edited pole is why"
    );
}

#[test]
fn a_wire_under_a_deck_is_said_to_run_below_it() {
    let deck = DeckSurface {
        outline: vec![
            (120.0, 520.0),
            (160.0, 520.0),
            (160.0, 540.0),
            (120.0, 540.0),
        ],
        height_m: 115.0,
    };
    let world = World {
        decks: vec![deck],
        ..World::flat()
    };
    let scene = line(&[100.0, 180.0]);
    let before = world.build(&scene, &[]);
    let p = pole(&before.net, "power/node/2/0");
    let after = world.build(&scene, &[moved(p, (180.0, 560.0))]);
    let text = message(&after, Rule::PowerWireLow);
    assert!(
        text.starts_with("The wires run ")
            && text.ends_with(
                "m below the top of a bridge deck, 6 m over it are needed; an edited pole is why"
            )
            && !text.contains('-'),
        "{text}"
    );
}

#[test]
fn a_narrow_model_between_two_samples_is_found() {
    let shape = KeptShape {
        kind: KeepKind::PlacedModel,
        outline: Outline::Ring {
            outer: vec![
                (130.3, 490.0),
                (130.7, 490.0),
                (130.7, 510.0),
                (130.3, 510.0),
            ],
            holes: Vec::new(),
        },
        trees_m: 2.0,
        bushes_m: 1.0,
        way: None,
        crown_air_m: None,
    };
    let pole_like = KeptShape {
        outline: Outline::Strip {
            line: vec![(150.4, 490.0), (150.4, 510.0)],
            half_m: 0.1,
        },
        ..shape.clone()
    };
    for shape in [shape, pole_like] {
        let world = World {
            surroundings: Surroundings {
                lines: Vec::new(),
                kept: vec![shape],
            },
            ..World::flat()
        };
        let built = world.build(&line(&[100.0, 180.0]), &[]);
        assert_eq!(
            count(&built, Rule::PowerWireLow),
            1,
            "{:#?}",
            built.violations
        );
    }
}
