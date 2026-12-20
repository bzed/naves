// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! An abandoned trackbed is a member of the corridor step (spec 5.2): held where it is drawn, and a road that gives way to the
//! track keeps its side of it.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

mod common;

use common::{quiet, setup, stages, trackbed_beside_road_project};
use naves_core::catalog::Family;
use naves_core::corridor::ROAD_MARGIN_M;
use naves_core::features::FeatureKind;
use naves_core::rail::TRACKBED_PATH_M;
use naves_core::railclear::distance_to;
use naves_core::roadfit::FitRules;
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
fn the_road_keeps_the_room_of_a_path_from_the_trackbed_it_gives_way_beside() {
    let (_dir, env, proj) = setup();
    let p = trackbed_beside_road_project(&proj);
    let after = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let bed = trackbed_of(&after);
    // the room of a road next to a path (spec 4.2): the road's half width and the path's, and the verge of each; the fit keeps
    // a piece within its tolerance of the line it was given. The trackbed runs towards the road and is nearer than that room at
    // its far end, where the road keeps its side and the step reports the lack: the pieces of the first half of the line (the
    // map's y runs against the fixture's) are those that can have it
    let tolerance = FitRules::road().lateral_tolerance_m;
    let mut checked = 0;
    for piece in after
        .pieces
        .iter()
        .filter(|p| p.family == Family::Asf1 && p.start.1 >= 500.0)
    {
        let middle = (
            f64::midpoint(piece.start.0, piece.end.0),
            f64::midpoint(piece.start.1, piece.end.1),
        );
        let room = piece.width / 2.0 + ROAD_MARGIN_M + ROAD_MARGIN_M + TRACKBED_PATH_M / 2.0;
        let gap = distance_to(middle, &bed).unwrap();
        assert!(
            gap >= room - tolerance,
            "the road piece at {middle:?} is {gap:.2} m from the trackbed, its room is {room:.2} m"
        );
        checked += 1;
    }
    assert!(checked > 0, "the fixture has a road");
}
