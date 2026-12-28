// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The grey set of the 7 m road: which roads are laid with it, where its pieces change to the brown ones, and what
//! happens at a junction, whose pieces have no grey arm.

#![expect(
    clippy::expect_used,
    reason = "test helper code; failing loudly is the point"
)]

mod common;

use std::collections::BTreeMap;

use common::road_of;
use naves_core::catalog::testing::{synthetic_catalog, synthetic_models};
use naves_core::catalog::{Family, GREY_PREFIX, PieceCatalog, RoadLook};
use naves_core::features::{Feature, FeatureKind};
use naves_core::overlay_end::{CAP_VISIBLE_INSIDE_M, GREY_CAP_VISIBLE_M, cap_deep_reach};
use naves_core::roadnet::{build_graph, chains};
use naves_core::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad, place_network};
use naves_formats::odol::OdolModel;

fn grey(mut feature: Feature) -> Feature {
    if let FeatureKind::Road { look, .. } = &mut feature.kind {
        *look = RoadLook::Grey;
    }
    feature
}

/// The feature as the build makes a town street small.
fn street(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut feature = grey(road_of(Family::Asf3, way, nodes, points));
    if let FeatureKind::Road { small_street, .. } = &mut feature.kind {
        *small_street = true;
    }
    feature
}

fn tertiary(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    road_of(Family::Asf3, way, nodes, points)
}

fn place(features: &[Feature], catalog: &PieceCatalog) -> PlacedNetwork {
    place_network(&build_graph(features), catalog).expect("the network is placed")
}

fn is_grey(road: &PlacedRoad) -> bool {
    road.model.contains(GREY_PREFIX)
}

fn caps(net: &PlacedNetwork) -> Vec<&PlacedRoad> {
    net.roads
        .iter()
        .filter(|r| r.kind == PlacedKind::EndCap)
        .collect()
}

/// The synthetic models after `change`, as a catalog.
fn catalog_after(change: impl FnOnce(&mut BTreeMap<String, OdolModel>)) -> PieceCatalog {
    let mut models = synthetic_models();
    change(&mut models);
    PieceCatalog::from_models(&models).expect("the models are complete")
}

/// Makes the road of way `id` with its nodes and points.
type MakeRoad = fn(i64, &[i64], &[(f64, f64)]) -> Feature;

const BEND: [(f64, f64); 4] = [
    (100.0, 500.0),
    (250.0, 500.0),
    (330.0, 560.0),
    (330.0, 700.0),
];

#[test]
fn a_grey_street_is_laid_with_grey_pieces_only_and_a_tertiary_road_with_brown_ones() {
    let catalog = synthetic_catalog();
    let nodes = [1, 2, 3, 4];
    let net = place(&[street(1, &nodes, &BEND)], &catalog);
    assert!(net.roads.len() > 10);
    assert!(net.roads.iter().all(is_grey), "{:?}", net.roads);
    assert_eq!(caps(&net).len(), 2, "a cap at each end, grey as well");
    let brown = place(&[tertiary(1, &nodes, &BEND)], &catalog);
    assert!(brown.roads.iter().all(|r| !is_grey(r)));
    // the sets have the same shapes here, so the two roads lie the same
    let places = |net: &PlacedNetwork| net.roads.iter().map(|r| r.origin).collect::<Vec<_>>();
    assert_eq!(places(&net), places(&brown));
    // family and width are those of the 7 m road
    assert!(net.roads.iter().all(|r| r.family == Family::Asf3));
}

#[test]
fn the_look_alone_makes_a_tertiary_road_grey_and_nothing_of_it_small() {
    let features = [grey(tertiary(1, &[1, 2, 3, 4], &BEND))];
    let graph = build_graph(&features);
    assert_eq!(graph.stretches[0].look, RoadLook::Grey);
    assert!(!graph.stretches[0].small_street);
    let net = place(&features, &synthetic_catalog());
    assert!(net.roads.iter().all(is_grey));
}

#[test]
fn a_family_with_one_set_ignores_the_look() {
    let net = place(
        &[grey(road_of(Family::Grav, 1, &[1, 2, 3, 4], &BEND))],
        &synthetic_catalog(),
    );
    assert!(net.roads.iter().all(|r| r.model.contains("grav_")));
}

#[test]
fn the_pieces_change_from_grey_to_brown_at_a_piece_boundary() {
    for flipped in [false, true] {
        // the street lies west of node 2, the tertiary road east of it
        let (a, b) = if flipped { (3, 1) } else { (1, 3) };
        let features = [
            street(1, &[a, 2], &[(100.0, 500.0), (333.0, 500.0)]),
            tertiary(2, &[2, b], &[(333.0, 500.0), (600.0, 540.0)]),
        ];
        let graph = build_graph(&features);
        assert_eq!(graph.stretches.len(), 2);
        assert_eq!(chains(&graph).len(), 1, "one road");
        let net = place(&features, &synthetic_catalog());
        assert!(net.gaps.is_empty(), "{:?}", net.gaps);
        assert!(net.overlays.is_empty(), "{:?}", net.overlays);
        assert_eq!(net.joins_without_junction, []);
        assert_eq!(net.chains.len(), 1);
        let run: Vec<&PlacedRoad> = net.chains[0].iter().map(|&i| &net.roads[i]).collect();
        let changes = run
            .windows(2)
            .filter(|w| is_grey(w[0]) != is_grey(w[1]))
            .count();
        assert_eq!(changes, 1, "one change of the set");
        for road in &run {
            let middle = f64::midpoint(road.start.x, road.end.x);
            // the piece that lies across the node goes to the side it has more of
            assert_eq!(is_grey(road), middle < 333.0, "{middle}: {}", road.model);
        }
        for pair in run.windows(2) {
            let step = (pair[1].start.x - pair[0].end.x).hypot(pair[1].start.y - pair[0].end.y);
            assert!(step < 1e-6, "{step} m between two pieces");
        }
    }
}

/// A through road along y = 500 and a side road to the north at x = 500.
fn t(through: MakeRoad, side: Feature) -> Vec<Feature> {
    vec![
        through(
            1,
            &[1, 2, 3],
            &[(100.0, 500.0), (500.0, 500.0), (900.0, 500.0)],
        ),
        side,
    ]
}

fn main_road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    road_of(Family::Asf2, way, nodes, points)
}

const NORTH: [(f64, f64); 2] = [(500.0, 500.0), (500.0, 900.0)];

fn junction_pieces(net: &PlacedNetwork) -> Vec<&str> {
    net.roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Junction)
        .map(|r| r.model.rsplit('\\').next().expect("a name"))
        .collect()
}

#[test]
fn no_junction_piece_with_a_brown_arm_lies_at_a_grey_road() {
    let catalog = synthetic_catalog();
    for features in [
        t(street, street(2, &[2, 4], &NORTH)),
        t(main_road, street(2, &[2, 4], &NORTH)),
        t(tertiary, street(2, &[2, 4], &NORTH)),
        t(street, road_of(Family::Mud, 2, &[2, 4], &NORTH)),
        t(street, tertiary(2, &[2, 4], &NORTH)),
    ] {
        let net = place(&features, &catalog);
        assert_eq!(junction_pieces(&net), Vec::<&str>::new());
        assert_eq!(net.overlays.len(), 1, "the roads are overlaid");
        assert!(net.gaps.is_empty(), "{:?}", net.gaps);
        assert!(
            net.junctions_refused.is_empty(),
            "the game has no such piece: nothing was refused"
        );
        // the side road ends on the through road with its own cap
        let cap = caps(&net)
            .into_iter()
            .find(|r| (r.start.x - 500.0).abs() < 20.0 && (r.start.y - 500.0).abs() < 20.0)
            .expect("the cap at the crossing");
        let FeatureKind::Road { look, .. } = features[1].kind else {
            unreachable!()
        };
        assert_eq!(is_grey(cap), look == RoadLook::Grey, "{}", cap.model);
    }
    // two brown roads keep the piece
    let net = place(&t(tertiary, tertiary(2, &[2, 4], &NORTH)), &catalog);
    assert_eq!(junction_pieces(&net), ["kr_t_asf3_asf3.p3d"]);
}

#[test]
fn a_bigger_road_keeps_its_piece_only_where_brown_side_arms_are_asked_for() {
    let catalog = synthetic_catalog().with_brown_side_arms();
    let pieces = |features: &[Feature]| {
        junction_pieces(&place(features, &catalog))
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pieces(&t(main_road, street(2, &[2, 4], &NORTH))),
        ["kr_t_asf2_asf3.p3d"]
    );
    let across = street(
        2,
        &[4, 2, 5],
        &[(500.0, 100.0), (500.0, 500.0), (500.0, 900.0)],
    );
    assert_eq!(pieces(&t(main_road, across)), ["kr_x_asf2_asf3.p3d"]);
    // a piece whose through road is brown is never one of them
    for features in [
        t(street, street(2, &[2, 4], &NORTH)),
        t(tertiary, street(2, &[2, 4], &NORTH)),
        t(street, main_road(2, &[2, 4], &NORTH)),
        t(street, road_of(Family::Mud, 2, &[2, 4], &NORTH)),
    ] {
        assert_eq!(pieces(&features), Vec::<String>::new());
    }
}

/// How far from the centre line of the road along y = 500 the visible line of the grey cap lies that ends the street
/// coming from the north at `x`.
fn visible_end(net: &PlacedNetwork, x: f64) -> f64 {
    let cap = caps(net)
        .into_iter()
        .filter(|r| (r.start.x - x).abs() < 1.0)
        .min_by(|a, b| a.start.y.total_cmp(&b.start.y))
        .expect("the cap at the crossing");
    let (opaque, faded) = (cap.start.y.max(cap.end.y), cap.start.y.min(cap.end.y));
    opaque + GREY_CAP_VISIBLE_M / 6.25 * (faded - opaque) - 500.0
}

#[test]
fn a_grey_cap_goes_deep_on_a_grey_road_and_stays_at_the_edge_of_another() {
    let catalog = synthetic_catalog();
    let deep = visible_end(
        &place(&t(street, street(2, &[2, 4], &NORTH)), &catalog),
        500.0,
    );
    assert!((deep - cap_deep_reach(3.5)).abs() < 0.3, "{deep}");
    for (through, half) in [(main_road as MakeRoad, 4.5), (tertiary, 3.5)] {
        let net = place(&t(through, street(2, &[2, 4], &NORTH)), &catalog);
        let at = visible_end(&net, 500.0);
        assert!((at - (half - CAP_VISIBLE_INSIDE_M)).abs() < 0.3, "{at}");
    }
}

#[test]
fn a_cap_on_a_road_that_changes_its_colour_there_goes_by_the_piece_it_lies_on() {
    let catalog = synthetic_catalog();
    let mut covered = [0, 0];
    // the crossing moves along the row of pieces, so that the piece across it is now of the one colour, now of the other
    for step in 0..10 {
        let x = 500.0 + 2.5 * f64::from(step);
        for east_first in [false, true] {
            // the through road is grey west of the crossing and brown east of it, drawn from either end
            let features = if east_first {
                [
                    tertiary(1, &[3, 2], &[(900.0, 500.0), (x, 500.0)]),
                    street(3, &[2, 1], &[(x, 500.0), (100.0, 500.0)]),
                    street(2, &[2, 4], &[(x, 500.0), (x, 700.0)]),
                ]
            } else {
                [
                    street(1, &[1, 2], &[(100.0, 500.0), (x, 500.0)]),
                    tertiary(3, &[2, 3], &[(x, 500.0), (900.0, 500.0)]),
                    street(2, &[2, 4], &[(x, 500.0), (x, 700.0)]),
                ]
            };
            let net = place(&features, &catalog);
            let on = net
                .roads
                .iter()
                .filter(|r| r.kind == PlacedKind::Piece)
                .filter(|r| r.start.y.max(r.end.y) < 501.0)
                .find(|r| r.start.x.min(r.end.x) + 0.1 < x && x < r.start.x.max(r.end.x) - 0.1);
            // the crossing may be right between two pieces
            let Some(on) = on else { continue };
            covered[usize::from(is_grey(on))] += 1;
            let wanted = if is_grey(on) {
                cap_deep_reach(3.5)
            } else {
                3.5 - CAP_VISIBLE_INSIDE_M
            };
            let at = visible_end(&net, x);
            assert!(
                (at - wanted).abs() < 0.3,
                "{x}, {east_first}: {at}, not {wanted}, on {}",
                on.model
            );
        }
    }
    assert!(covered.iter().all(|n| *n > 2), "both colours: {covered:?}");
}

#[test]
fn a_grey_set_without_an_arc_never_takes_the_brown_one() {
    let bend = [(100.0, 500.0), (300.0, 500.0), (400.0, 600.0)];
    let full = place(&[street(1, &[1, 2, 3], &bend)], &synthetic_catalog());
    // the size (`_30 25`) of an arc that this bend is laid with when the set is whole
    let size = full
        .roads
        .iter()
        .find_map(|r| {
            let size = r.model.rsplit_once('_')?.1.strip_suffix(".p3d")?;
            size.contains(' ').then(|| format!("_{size}.p3d"))
        })
        .expect("the bend has an arc");
    let arc = |model: &str| model.ends_with(&size);
    let less = catalog_after(|models| {
        models.retain(|path, _| !(path.contains(GREY_PREFIX) && arc(path)));
    });
    let net = place(&[street(1, &[1, 2, 3], &bend)], &less);
    assert!(net.roads.iter().all(is_grey));
    assert!(net.roads.iter().all(|r| !arc(&r.model)));
    // nor does a road that goes on brown: what lies on the street is grey
    let mixed = [
        street(1, &[1, 2, 3], &bend),
        tertiary(2, &[3, 4], &[(400.0, 600.0), (600.0, 800.0)]),
    ];
    let net = place(&mixed, &less);
    assert!(net.roads.iter().any(|r| !is_grey(r)));
    for road in &net.roads {
        let middle = f64::midpoint(road.start.x, road.end.x);
        if (middle - 400.0).abs() > 5.0 {
            assert_eq!(is_grey(road), middle < 400.0, "{middle}: {}", road.model);
        }
    }
}

#[test]
fn without_the_grey_set_a_street_is_brown_and_the_build_says_so_once() {
    let none = catalog_after(|models| models.retain(|path, _| !path.contains(GREY_PREFIX)));
    let features = [
        street(1, &[1, 2, 3, 4], &BEND),
        street(2, &[11, 12], &[(100.0, 100.0), (400.0, 100.0)]),
    ];
    let net = place(&features, &none);
    assert_ne!(net.roads.len(), 0);
    assert!(net.roads.iter().all(|r| !is_grey(r)));
    let said: Vec<&String> = net
        .warnings
        .iter()
        .filter(|w| w.contains("structures_sakhal.pbo"))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", net.warnings);
    assert!(said[0].contains('2'), "it counts the streets: {}", said[0]);
    // brown streets have the brown junction pieces
    let net = place(&t(street, street(2, &[2, 4], &NORTH)), &none);
    assert_eq!(junction_pieces(&net), ["kr_t_asf3_asf3.p3d"]);
    // nothing is said where no road is grey
    let net = place(&[tertiary(1, &[1, 2, 3, 4], &BEND)], &none);
    assert!(net.warnings.is_empty(), "{:?}", net.warnings);
}

#[test]
fn a_grey_piece_that_fits_no_brown_one_is_not_used() {
    // a game update that made the grey 25 m straight longer than the brown one
    let odd = catalog_after(|models| {
        let key = |p: &str| format!("dz\\structures_sakhal\\roads\\parts\\{GREY_PREFIX}_{p}.p3d");
        let long = models[&key("25")].clone();
        let mut long = long;
        for (name, points) in &mut long.memory {
            if name.ends_with('e') {
                points[0][2] += 3.0;
            }
        }
        models.insert(key("25"), long);
    });
    assert!(
        !odd.grey()
            .iter()
            .any(|p| p.model.ends_with("asf3sakhal_25.p3d"))
    );
    assert!(odd.grey().iter().any(|p| p.model.ends_with("_12.p3d")));
    assert_eq!(
        odd.warnings()
            .iter()
            .filter(|w| w.contains("asf3sakhal_25"))
            .count(),
        1
    );
}

#[test]
fn a_brown_piece_without_a_grey_one_is_named() {
    // a street of the grey set can then not follow every line a brown one follows
    let less = catalog_after(|models| models.retain(|path, _| !path.contains("asf3sakhal_12")));
    let named: Vec<&String> = less
        .warnings()
        .iter()
        .filter(|w| w.contains("asf3_12"))
        .collect();
    assert_eq!(named.len(), 1, "{:?}", less.warnings());
    // the complete set, and a game without the archive (which the build tells once), say nothing
    let none = catalog_after(|models| models.retain(|path, _| !path.contains(GREY_PREFIX)));
    for catalog in [synthetic_catalog(), none] {
        assert!(
            !catalog.warnings().iter().any(|w| w.contains("grey")),
            "{:?}",
            catalog.warnings()
        );
    }
}

#[test]
fn a_grey_street_shorter_than_a_piece_between_brown_ones_leaves_no_gap() {
    // 4 m of street: whichever way it goes, the brown pieces of both sides cover it or one grey piece does
    for length in [2.0, 4.0, 8.0] {
        let (a, b) = (333.0, 333.0 + length);
        let features = [
            tertiary(1, &[1, 2], &[(100.0, 500.0), (a, 500.0)]),
            street(2, &[2, 3], &[(a, 500.0), (b, 500.0)]),
            tertiary(3, &[3, 4], &[(b, 500.0), (600.0, 500.0)]),
        ];
        let net = place(&features, &synthetic_catalog());
        assert_eq!(net.chains.len(), 1, "one road");
        assert!(net.gaps.is_empty(), "{length}: {:?}", net.gaps);
        assert!(net.overlays.is_empty() && net.joins_without_junction.is_empty());
        let run: Vec<&PlacedRoad> = net.chains[0].iter().map(|&i| &net.roads[i]).collect();
        for pair in run.windows(2) {
            let step = (pair[1].start.x - pair[0].end.x).hypot(pair[1].start.y - pair[0].end.y);
            assert!(step < 0.01, "{length}: {step} m between two pieces");
        }
        let grey: Vec<_> = run.iter().filter(|r| is_grey(r)).collect();
        assert!(grey.len() <= 1, "{length}: {grey:?}");
        for road in grey {
            let middle = f64::midpoint(road.start.x, road.end.x);
            assert!((a..=b).contains(&middle), "{length}: {middle}");
        }
        // no cap in the middle of the road
        assert_eq!(caps(&net).len(), 2);
        assert!(caps(&net).iter().all(|c| !is_grey(c)));
    }
}

#[test]
fn the_catalog_knows_the_grey_pieces_as_road_parts() {
    let catalog = synthetic_catalog();
    assert_eq!(catalog.grey().len(), catalog.pieces(Family::Asf3).len());
    for piece in catalog.grey() {
        assert!(catalog.is_road_part(&piece.model));
        assert!(catalog.footprint(&piece.model).is_some());
        assert_eq!(RoadLook::of_model(&piece.model), RoadLook::Grey);
    }
    // the brown set does not hold them
    assert!(
        catalog
            .pieces(Family::Asf3)
            .iter()
            .all(|p| RoadLook::of_model(&p.model) == RoadLook::Own)
    );
}

#[test]
fn a_grey_loop_that_comes_back_to_its_own_crossing_is_laid_whole() {
    // no piece at the crossing: the loop still ends on the street instead of running through the node twice
    let features = [street(
        1,
        &[1, 2, 3, 4, 5, 2],
        &[
            (500.0, 400.0),
            (500.0, 500.0),
            (500.0, 560.0),
            (560.0, 560.0),
            (560.0, 500.0),
            (500.0, 500.0),
        ],
    )];
    let net = place(&features, &synthetic_catalog());
    let laid: f64 = net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece)
        .map(|r| (r.end.x - r.start.x).hypot(r.end.y - r.start.y))
        .sum();
    assert!((290.0..=350.0).contains(&laid), "{laid} m laid of 340 m");
    assert!(net.gaps.is_empty(), "{:?}", net.gaps);
}

#[test]
fn a_loop_that_ends_under_three_arms_goes_by_the_piece_it_lies_on() {
    let catalog = synthetic_catalog();
    // a road from the south goes on as a loop that comes back from the east, and a fourth arm leads west. The loop starts
    // on the row of pieces of the southern road, whichever of the three other arms comes first and whether the
    // straightest two of them have one colour or not. Where its opaque part ends, by colours and the way id of that road:
    let start = |stem_grey: bool, loop_grey: bool, west_grey: bool, (stem, west): (i64, i64)| {
        let paint = |is: bool, f: Feature| if is { grey(f) } else { f };
        let crossing = (500.0, 500.0);
        let round = [
            crossing,
            (500.0, 570.0),
            (570.0, 570.0),
            (570.0, 500.0),
            crossing,
        ];
        let features = [
            paint(
                stem_grey,
                tertiary(stem, &[1, 2], &[(500.0, 380.0), crossing]),
            ),
            paint(loop_grey, tertiary(2, &[2, 3, 4, 5, 2], &round)),
            paint(
                west_grey,
                tertiary(west, &[2, 6], &[crossing, (380.0, 540.0)]),
            ),
        ];
        let net = place(&features, &catalog);
        caps(&net)
            .into_iter()
            .filter(|r| r.slot.stretch.starts_with("2:") && (r.start.x - 500.0).abs() < 0.1)
            .map(|r| r.start.y.max(r.end.y))
            .next()
            .expect("the cap at the start of the loop")
    };
    for loop_grey in [false, true] {
        let mut at = Vec::new();
        for stem_grey in [false, true] {
            let found: Vec<f64> = [(1, 3), (3, 1)]
                .into_iter()
                .flat_map(|ids| [false, true].map(|west| (ids, west)))
                // all brown, the crossing has a junction piece or none, but no change of colour
                .filter(|(_, west)| stem_grey || loop_grey || *west)
                .map(|(ids, west)| start(stem_grey, loop_grey, west, ids))
                .collect();
            for y in &found {
                assert!(
                    (y - found[0]).abs() < 0.2,
                    "{stem_grey} {loop_grey}: {found:?}"
                );
            }
            at.push(found[0]);
        }
        assert!((at[0] - at[1]).abs() > 1.0, "the colour matters: {at:?}");
    }
}
