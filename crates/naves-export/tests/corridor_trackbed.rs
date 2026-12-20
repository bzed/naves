// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! An abandoned trackbed is a member of the corridor step (spec 5.2): held where it is drawn, and a road that gives way to the
//! track keeps its side of it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

mod common;

use common::{
    assert_golden, golden_text, quiet, setup, sloped_corridor_project, stages,
    trackbed_beside_road_project, trackbed_beside_track_project, trackbed_bridge_project,
};
use naves_core::catalog::Family;
use naves_core::corridor::{Cause, ROAD_MARGIN_M};
use naves_core::features::FeatureKind;
use naves_core::rail::TRACKBED_PATH_M;
use naves_core::railclear::distance_to;
use naves_core::roadfit::FitRules;
use naves_core::validate::Rule;
use naves_export::generate::{Generated, Stages, generate_with};

/// The corridor step on, the rest of the build as it is.
fn on() -> Stages {
    Stages {
        corridor: true,
        ..stages(true)
    }
}

/// The corridor step off.
fn off() -> Stages {
    Stages {
        corridor: false,
        ..stages(true)
    }
}

/// Where the segments `a`-`b` and `c`-`d` cross, if they do.
fn crosses(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let side = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// A segment of a line, in map metres.
type Segment = ((f64, f64), (f64, f64));

/// The segments of the road pieces the build laid (the primary road of the fixture is the only `Asf1` there is).
fn road_segments(out: &Generated) -> Vec<Segment> {
    out.pieces
        .iter()
        .filter(|piece| piece.family == Family::Asf1)
        .map(|piece| (piece.start, piece.end))
        .collect()
}

/// The line of the trackbed (way 212), where the build drew it.
fn trackbed_of(out: &Generated) -> Vec<(f64, f64)> {
    out.features
        .iter()
        .find(|f| f.way_id == 212 && matches!(f.kind, FeatureKind::Path { trackbed: true, .. }))
        .map(|f| f.points.clone())
        .unwrap()
}

/// How often the road pieces cross the line of the trackbed.
fn crossings(road: &[Segment], bed: &[(f64, f64)]) -> usize {
    road.iter()
        .map(|&(a, b)| {
            bed.windows(2)
                .filter(|t| matches!(t, [c, d] if crosses(a, b, *c, *d)))
                .count()
        })
        .sum()
}

#[test]
fn a_road_that_gives_way_to_the_track_does_not_cross_the_trackbed_beside_it() {
    let (_dir, env, proj) = setup();
    let p = trackbed_beside_road_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), off(), &quiet).unwrap();
    let after = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = after.corridor.as_ref().expect("the corridor step ran");
    // without the trackbed as a member the step moves the road 7 m east, across the trackbed; with it the road keeps its side
    // and the track gives way instead
    assert!(!report.moved.is_empty(), "the fixture moves something");
    let (road_before, road_after) = (road_segments(&before), road_segments(&after));
    assert!(!road_before.is_empty() && !road_after.is_empty());
    let bed = trackbed_of(&after);
    assert_eq!(
        bed,
        trackbed_of(&before),
        "the trackbed is where it is drawn"
    );
    assert_eq!(
        crossings(&road_before, &bed),
        0,
        "the unmoved road is on one side"
    );
    assert_eq!(
        crossings(&road_after, &bed),
        0,
        "the step made a crossing with the trackbed: {road_after:?} against {bed:?}"
    );
}

#[test]
fn the_step_never_takes_a_road_nearer_to_a_trackbed_than_its_room_or_than_it_was() {
    let (_dir, env, proj) = setup();
    let p = trackbed_beside_road_project(&proj);
    let before = generate_with(&proj, &p, &env.tools(), off(), &quiet).unwrap();
    let after = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let bed = trackbed_of(&after);
    // the room of a road next to a path (spec 4.2): the road's half width and the path's, and the verge of each; the fit keeps
    // a piece within its tolerance of the line it was given
    let tolerance = FitRules::road().lateral_tolerance_m;
    let pieces = |out: &Generated| -> Vec<(f64, (f64, f64))> {
        out.pieces
            .iter()
            .filter(|p| p.family == Family::Asf1)
            .map(|p| {
                (
                    p.width,
                    (
                        f64::midpoint(p.start.0, p.end.0),
                        f64::midpoint(p.start.1, p.end.1),
                    ),
                )
            })
            .collect()
    };
    let (was, now) = (pieces(&before), pieces(&after));
    assert!(!now.is_empty() && was.len() == now.len());
    let mut kept = 0;
    for (&(width, from), &(_, at)) in was.iter().zip(&now) {
        let room = width / 2.0 + ROAD_MARGIN_M + ROAD_MARGIN_M + TRACKBED_PATH_M / 2.0;
        let (gap_was, gap_now) = (
            distance_to(from, &bed).unwrap(),
            distance_to(at, &bed).unwrap(),
        );
        // the room it asks for, or what it had where the fixture never had that room
        assert!(
            gap_now >= room.min(gap_was) - tolerance,
            "the road piece at {at:?} is {gap_now:.2} m from the trackbed, it was {gap_was:.2} m and its room is {room:.2} m"
        );
        kept += 1;
    }
    assert!(kept > 0);
}

#[test]
fn a_road_still_short_of_the_room_of_a_trackbed_is_a_corridor_exception_naming_it() {
    let (_dir, env, proj) = setup();
    let p = trackbed_beside_road_project(&proj);
    let after = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    // the run of the road against the trackbed is a finding that names the pair; its holder is the trackbed, or a more useful
    // cause of the road where it has one (here the crossing the drawn lines make)
    let found: Vec<&str> = after
        .violations
        .iter()
        .filter(|v| v.rule == Rule::CorridorException)
        .map(|v| v.message.as_str())
        .filter(|m| m.contains("road 212:"))
        .collect();
    assert!(!found.is_empty(), "{:?}", after.violations);
}

#[test]
fn a_trackbed_asks_no_room_of_a_live_track_beside_it() {
    let (_dir, env, proj) = setup();
    let p = trackbed_beside_track_project(&proj);
    let after = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    // no group is made of a track and a trackbed: nothing is moved, measured short or reported
    // (a build with no group has no report at all)
    if let Some(report) = after.corridor.as_ref() {
        assert!(report.moved.is_empty(), "{:?}", report.moved);
        assert!(
            report.before.is_empty() && report.after.is_empty(),
            "{:?}",
            report.before
        );
        assert_eq!(report.exceptions.len(), 0);
    }
    // and the build is what it is with the step off
    let off = generate_with(&proj, &p, &env.tools(), off(), &quiet).unwrap();
    assert_eq!(golden_text(&off), golden_text(&after));
}

#[test]
fn a_build_without_a_trackbed_is_what_it_was_before_the_trackbeds_were_members() {
    // the road is moved for the track and no trackbed is there: the corridor step's whole output stands as the golden made at
    // 8f3522a4, the commit before part B6
    let (_dir, env, proj) = setup();
    let p = sloped_corridor_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert!(out.corridor.as_ref().is_some_and(|r| !r.moved.is_empty()));
    assert_golden("corridor_no_trackbed_golden.txt", &golden_text(&out));
}

#[test]
fn an_abandoned_bridge_leads_nothing_up_to_it_in_the_step() {
    // no bridge is built over a trackbed (`rail_bridge_not_built`): the road across the line before the bridge's end is not
    // told that a bridge is built there, and no member of the step carries the approach of one
    let (_dir, env, proj) = setup();
    let p = trackbed_bridge_project(&proj);
    let after = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = after.corridor.as_ref().expect("the corridor step ran");
    // the fixture really has the road across the trackbed held there (the crossing)
    assert!(
        report
            .holds
            .values()
            .flatten()
            .any(|hold| hold.cause == Cause::Crossing),
        "{:?}",
        report.holds
    );
    let bridges: Vec<_> = report
        .holds
        .iter()
        .flat_map(|(id, holds)| holds.iter().map(move |hold| (id, hold)))
        .filter(|(_, hold)| hold.cause == Cause::Bridge)
        .collect();
    assert!(bridges.is_empty(), "{bridges:?}");
}
