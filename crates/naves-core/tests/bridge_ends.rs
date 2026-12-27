// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ends of the bridges: where a road is not over the deck it has ground under it (`naves_core::bridge_ends`).

mod waterfix;

use naves_core::bridge_ends::{HOLE_MIN_M, close_ends, end_holes};
use naves_core::bridgeground::BridgeSpan;
use naves_core::catalog::PartShape;
use naves_core::corridor::Pt;
use naves_core::heightmap::Heightmap;
use naves_core::profile::RoadStrip;
use waterfix::grid;

const CELL: f64 = 4.0;
const ROAD: f64 = 100.0;

/// A road of 6 m along `joints`, with `bridge` telling its segments on a bridge.
fn road(joints: &[(f64, f64, f64)], bridge: &[bool]) -> RoadStrip {
    RoadStrip {
        slots: vec![0; joints.len().saturating_sub(1)],
        joints: joints.to_vec(),
        bridge: bridge.to_vec(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: 3.0,
        rank: 5,
    }
}

/// A bridge from `a` to `b` at the height of the road, 4 m to each side.
fn span(a: Pt, b: Pt, own: Vec<usize>) -> BridgeSpan {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    BridgeSpan {
        stretch: "deck".to_string(),
        first: (a.0, a.1, ROAD),
        second: (b.0, b.1, ROAD),
        shape: PartShape::level(length, 1.0, 4.0),
        own_strips: own,
    }
}

/// A place `along` metres along the diagonal through (200, 200).
fn diagonal(along: f64) -> Pt {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    (200.0 + along * s, 200.0 + along * s)
}

/// A bridge of 20 m that crosses the grid at 45 degrees with the road that leads over it, and ground at the road's height
/// but for the channel under the deck: every vertex up to `beyond` metres past the ends lies 4 m down.
fn skewed(beyond: f64) -> (Vec<RoadStrip>, Vec<BridgeSpan>, Heightmap) {
    let (a, b) = (diagonal(-10.0), diagonal(10.0));
    let (start, end) = (diagonal(-80.0), diagonal(80.0));
    let strips = vec![road(
        &[
            (start.0, start.1, ROAD),
            (a.0, a.1, ROAD),
            (b.0, b.1, ROAD),
            (end.0, end.1, ROAD),
        ],
        &[false, true, false],
    )];
    let ground = grid(CELL, 400.0, |x, y| {
        let along = (x + y - 400.0) * std::f64::consts::FRAC_1_SQRT_2;
        if along.abs() < 10.0 + beyond {
            ROAD - 4.0
        } else {
            ROAD
        }
    });
    (strips, vec![span(a, b, vec![0])], ground)
}

/// The holes on `ground`, over the whole width.
fn holes(
    strips: &[RoadStrip],
    spans: &[BridgeSpan],
    ground: &Heightmap,
) -> Vec<naves_core::bridge_ends::EndHole> {
    end_holes(strips, spans, &|p| ground.sample_game(p.0, p.1), 1.0)
}

#[test]
fn a_road_over_a_corner_cut_for_the_channel_has_a_hole_at_each_end() {
    let (strips, spans, ground) = skewed(2.0);
    let found = holes(&strips, &spans, &ground);
    assert_eq!(found.len(), 2, "{found:?}");
    for hole in &found {
        assert_eq!(hole.bridge, "deck");
        assert!(hole.depth_m > 1.0 && hole.depth_m <= 4.0, "{hole:?}");
        assert!(hole.area_m2 > 2.0, "{hole:?}");
    }
    // ground up to the deck on both sides is none
    let (strips, spans, _) = skewed(2.0);
    let whole = grid(CELL, 400.0, |_, _| ROAD - 0.9 * HOLE_MIN_M);
    assert_eq!(holes(&strips, &spans, &whole), []);
}

#[test]
fn the_ground_comes_up_to_the_road_before_a_skewed_deck_and_stays_down_under_it() {
    for beyond in [0.0, 2.0, 5.0] {
        let (strips, spans, mut ground) = skewed(beyond);
        let before = ground.clone();
        let raised = close_ends(&mut ground, &strips, &spans, &[]);
        assert!(!raised.is_empty(), "nothing raised at {beyond}");
        assert_eq!(holes(&strips, &spans, &ground), [], "{beyond}");
        for (index, (old, new)) in before.h.iter().zip(&ground.h).enumerate() {
            assert!(new >= old, "vertex {index} was lowered");
            assert_eq!(raised.get(&index).copied(), (new > old).then_some(*old));
            assert!(f64::from(*new) <= ROAD, "vertex {index} lies over the road");
        }
        // the channel is still open under the middle of the deck
        let middle = diagonal(0.0);
        assert!(ground.sample_game(middle.0, middle.1) < ROAD - 3.9);
        // and the ground nowhere comes through the deck
        for k in 0..=80 {
            let p = diagonal(-10.0 + 0.25 * f64::from(k));
            assert!(
                ground.sample_game(p.0, p.1) < ROAD,
                "through the deck at {p:?}"
            );
        }
    }
}

#[test]
fn the_ground_before_a_bridge_follows_the_grade_of_the_road() {
    // a road that climbs 10 % to the deck
    let (a, b) = (diagonal(-10.0), diagonal(10.0));
    let start = diagonal(-80.0);
    let strips = vec![road(
        &[
            (start.0, start.1, ROAD - 7.0),
            (a.0, a.1, ROAD),
            (b.0, b.1, ROAD),
        ],
        &[false, true],
    )];
    let spans = [span(a, b, vec![0])];
    let mut ground = grid(CELL, 400.0, |_, _| ROAD - 12.0);
    close_ends(&mut ground, &strips, &spans, &[]);
    let p = diagonal(-14.0);
    let there = ground.sample_game(p.0, p.1);
    assert!((there - (ROAD - 0.4)).abs() < 0.1, "{there}");
}

#[test]
fn a_road_that_meets_the_bridge_at_its_end_has_ground_too_and_one_below_it_stays_free() {
    let (mut strips, spans, ground) = skewed(5.0);
    // it starts at the end of the deck and leaves across the road
    let end = diagonal(12.0);
    strips.push(road(
        &[(end.0, end.1, ROAD), (end.0 + 60.0, end.1 - 60.0, ROAD)],
        &[false],
    ));
    let own = |found: &[naves_core::bridge_ends::EndHole]| -> f64 {
        found.iter().map(|hole| hole.area_m2).sum()
    };
    let both = own(&holes(&strips, &spans, &ground));
    let one = own(&holes(&strips[..1], &spans, &ground));
    assert!(
        both > one + 1.0,
        "the second road is not read: {both}, {one}"
    );
    let mut closed = ground.clone();
    close_ends(&mut closed, &strips, &spans, &[]);
    assert_eq!(holes(&strips, &spans, &closed), []);
    // a road 4 m further down beside the end of the deck keeps the ground off itself
    let (strips, spans, mut ground) = skewed(5.0);
    let under = ROAD - 4.0;
    let mut with = strips.clone();
    let (from, to) = (diagonal(5.0), diagonal(5.0));
    with.push(road(
        &[
            (from.0 - 60.0, from.1 + 60.0, under),
            (to.0 + 60.0, to.1 - 60.0, under),
        ],
        &[false],
    ));
    close_ends(&mut ground, &with, &spans, &[]);
    let p = diagonal(5.0);
    assert!(ground.sample_game(p.0, p.1) <= under + 1e-3);
}

#[test]
fn where_two_steps_of_a_grid_meet_no_road_ends() {
    let (a, m, b) = (diagonal(-10.0), diagonal(0.0), diagonal(10.0));
    let strips = vec![road(
        &[(a.0, a.1, ROAD), (m.0, m.1, ROAD), (b.0, b.1, ROAD)],
        &[true, true],
    )];
    let spans = [span(a, m, vec![0]), span(m, b, vec![0])];
    let mut ground = grid(CELL, 400.0, |_, _| ROAD - 6.0);
    assert_eq!(holes(&strips, &spans, &ground), []);
    assert!(close_ends(&mut ground, &strips, &spans, &[]).is_empty());
}

#[test]
fn ground_shaped_by_hand_stays_as_it_is() {
    let (strips, spans, mut ground) = skewed(2.0);
    let before = ground.clone();
    let held = vec![true; ground.h.len()];
    assert_eq!(close_ends(&mut ground, &strips, &spans, &held).len(), 0);
    assert_eq!(ground.h, before.h);
    assert_eq!(holes(&strips, &spans, &ground).len(), 2);
}
