// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How far the square end of a road shows beyond the road it ends under.

use naves_core::overlay_end::{
    END_REACH_M, EndUnder, MAX_FIT_DEPTHS, MIN_UNDER_M, RETRY_DEPTH_STEP_M, best_line_depth,
    candidate_depths, default_depth, exposure, exposure_cap, fit_depths, meeting_angle_deg,
    shortfall,
};
use naves_core::roadfit::Pose;

fn straight(top_half: f64) -> EndUnder {
    EndUnder {
        top: vec![(-50.0, 0.0), (50.0, 0.0)],
        top_half,
    }
}

fn end(x: f64, y: f64, deg: f64) -> Pose {
    Pose {
        x,
        y,
        heading: deg.to_radians(),
    }
}

#[test]
fn a_square_end_a_metre_and_a_half_in_is_covered() {
    // a dirt track (half 2.5) on a dirt track, at right angles, its end 1.5 m from the centre line
    assert!(exposure(end(0.0, 1.5, 180.0), 2.5, &straight(2.5)).abs() < 1e-9);
}

#[test]
fn an_end_at_the_edge_shows_by_the_reach() {
    // site 68: an end at the nominal edge shows by END_REACH_M
    let e = exposure(end(0.0, 2.5, 180.0), 2.5, &straight(2.5));
    assert!((e - END_REACH_M).abs() < 1e-9, "{e}");
}

#[test]
fn an_oblique_end_shows_by_its_far_corner() {
    // a track (half 2.5) at 45 degrees on asphalt 3 (half 3.5), its end 1.24 m from the centre line: the corners
    // lie 1.24 ± 2.5·cos 45° off it, the limit is 2.5
    let e = exposure(end(0.0, 1.24, 225.0), 2.5, &straight(3.5));
    let want = 1.24 + 2.5 * 45_f64.to_radians().cos() - 2.5;
    assert!((e - want).abs() < 1e-6, "{e}");
}

#[test]
fn an_end_past_the_centre_line_is_covered_while_its_corners_are() {
    assert!(exposure(end(0.0, -0.5, 180.0), 2.5, &straight(3.5)).abs() < 1e-9);
}

#[test]
fn the_band_of_a_bent_road_follows_the_bend() {
    // the top road bends by 30 degrees at the origin; an end beside the second leg, 1 m off it, is covered,
    // though it lies far off the tangent of the first leg
    let a = 30_f64.to_radians();
    let under = EndUnder {
        top: vec![(-50.0, 0.0), (0.0, 0.0), (50.0 * a.cos(), 50.0 * a.sin())],
        top_half: 3.5,
    };
    let (x, y) = (20.0 * a.cos() - a.sin(), 20.0 * a.sin() + a.cos());
    // square to the second leg, pointing into it
    let pose = end(x, y, 180.0 - 30.0);
    assert!(exposure(pose, 2.5, &under).abs() < 1e-9);
}

#[test]
fn bad_input_is_never_covered() {
    assert!(exposure(end(f64::NAN, 0.0, 180.0), 2.5, &straight(2.5)).is_infinite());
    let point = EndUnder {
        top: vec![(0.0, 0.0)],
        top_half: 2.5,
    };
    assert!(exposure(end(0.0, 0.0, 180.0), 2.5, &point).is_infinite());
    assert!(exposure(end(0.0, 0.0, 180.0), f64::NAN, &straight(2.5)).is_infinite());
    assert!(exposure(end(0.0, 0.0, 180.0), 2.5, &straight(f64::INFINITY)).is_infinite());
}

#[test]
fn the_meeting_angle_is_folded() {
    for (deg, want) in [
        (180.0, 90.0),
        (225.0, 45.0),
        (315.0, 45.0),
        (90.0, 0.0),
        (20.0, 70.0),
    ] {
        let got = meeting_angle_deg(end(0.0, 1.0, deg), &straight(2.5));
        assert!((got - want).abs() < 1e-9, "{deg}: {got}");
    }
}

#[test]
fn depths_start_with_the_old_default_and_end_at_the_minimum() {
    let d = candidate_depths(5.0);
    assert!((d[0] - 3.0).abs() < 1e-9, "{d:?}");
    assert!((d[1] - 4.0).abs() < 1e-9, "{d:?}");
    assert!((d[2] - 3.5).abs() < 1e-9, "{d:?}"); // steps of DEPTH_STEP_M = 0.5
    assert!((d[d.len() - 1] - MIN_UNDER_M).abs() < 1e-9, "{d:?}");
    assert!(d[1..].windows(2).all(|w| w[0] > w[1]), "{d:?}");
    assert!(d.iter().all(|x| (MIN_UNDER_M..=4.0).contains(x)), "{d:?}");
    // no depth twice: at a half width of 2.5 the default 1.25 lies on the grid that starts at 1.5
    let d = candidate_depths(2.5);
    let mut s = d.clone();
    s.sort_by(f64::total_cmp);
    s.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert_eq!(s.len(), d.len(), "{d:?}");
}

/// A lower road that meets the road along y = 0 at right angles from the north, cut `d` metres from the crossing:
/// its corners lie `d` metres off the centre line, so it shows by `d − limit`.
fn from_the_north(d: f64) -> Pose {
    end(0.0, d, 180.0)
}

#[test]
fn the_best_depth_on_the_line_is_the_one_that_shows_least() {
    // the corners reach 1.5 m from the centre line at the shallowest cut of all, so every depth up to 1.5 shows
    // nothing; the tie goes to the depth nearest the default one (1.25 m), which is the depth the end is placed at
    // today, so a straight end that is already hidden is not moved
    let under = straight(2.5);
    let (depth, shows) =
        best_line_depth(5.0, 2.5, &under, from_the_north).expect("nothing searched");
    assert!((depth - default_depth(2.5)).abs() < 1e-9, "{depth}");
    assert!(shows.abs() < 1e-9, "{shows}");
    // and it is the exposure that sweeping finds nowhere better for: a deep cut shows
    assert!(exposure(from_the_north(2.0), 2.5, &under) > 0.0);
}

#[test]
fn of_depths_that_show_the_same_the_one_nearest_the_default_depth_wins() {
    // a lower road that comes towards the line, crosses it and goes out again: it lies wholly in the band only
    // between 0.2 m and 0.8 m from the crossing, so several depths hide it and the default depth (1.25 m) is not
    // one of them; then the hidden depth nearest the default one wins
    let under = straight(2.5);
    let swerving = |d: f64| end(0.0, 4.0 * (d - 0.5).abs(), 180.0);
    for d in [0.2, 0.5, 0.8] {
        assert!(exposure(swerving(d), 2.5, &under).abs() < 1e-9, "{d}");
    }
    assert!(exposure(swerving(default_depth(2.5)), 2.5, &under) > 0.0);
    let (depth, shows) = best_line_depth(5.0, 2.5, &under, swerving).expect("nothing searched");
    assert!(shows.abs() < 1e-9, "{shows}");
    assert!((depth - 0.8).abs() < 1e-9, "{depth}");
}

#[test]
fn the_search_nothing_to_search_over_answers_nothing() {
    let under = straight(2.5);
    for most in [f64::NAN, f64::INFINITY, MIN_UNDER_M / 2.0, -1.0] {
        assert!(
            best_line_depth(most, 2.5, &under, from_the_north).is_none(),
            "{most}"
        );
    }
}

#[test]
fn the_depths_to_fit_are_the_best_one_then_the_coarse_ones_then_its_neighbours() {
    let under = straight(5.0);
    let d = fit_depths(MIN_UNDER_M, 5.0, &under);
    assert!((d[0] - MIN_UNDER_M).abs() < 1e-9, "{d:?}");
    // the coarse depths are all in there, right after the best one, so a fit can never come out worse than the
    // fixed order it replaces
    for coarse in candidate_depths(5.0) {
        assert!(
            d.iter().any(|x| (x - coarse).abs() < 1e-9),
            "{coarse} in {d:?}"
        );
    }
    // then the neighbours of the best, nearest first: nothing shallower than the minimum is left, so the nearest is
    // the deeper cut
    assert!(
        d.iter()
            .any(|x| (x - (MIN_UNDER_M + RETRY_DEPTH_STEP_M)).abs() < 1e-9),
        "{d:?}"
    );
    assert!(d.windows(2).all(|w| (w[0] - w[1]).abs() >= 0.05), "{d:?}");
    assert!(d.iter().all(|x| (MIN_UNDER_M..=5.0).contains(x)), "{d:?}");
    // the list is bounded, so that one end costs a bounded number of fits
    assert!(d.len() <= MAX_FIT_DEPTHS, "{} depths: {d:?}", d.len());
    // and the depths beyond the part's length are left out
    let d = fit_depths(MIN_UNDER_M, 2.0, &under);
    assert!(d.iter().all(|x| *x <= 2.0 + 1e-9), "{d:?}");
    assert!(d.iter().any(|x| (x - 2.0).abs() < 1e-9), "{d:?}");
}

#[test]
fn no_end_under_the_road_shows_more_than_the_cap() {
    // the worst square end that still lies on the road: its centre on the far edge, square to the road
    let under = straight(2.5);
    let cap = exposure_cap(2.5, &under);
    assert!((cap - 5.0).abs() < 1e-9);
    assert!(exposure(end(0.0, 2.5, 180.0), 2.5, &under) <= cap);
    // an end 20 m off the road shows more than that
    assert!(exposure(end(0.0, 20.0, 180.0), 2.5, &under) > cap);
}

#[test]
fn the_shortfall_is_the_distance_from_the_edge_of_the_road() {
    let under = straight(2.5);
    assert!((shortfall(end(0.0, 20.0, 180.0), &under) - 17.5).abs() < 1e-9);
    assert!(shortfall(end(0.0, 1.0, 180.0), &under).abs() < 1e-9);
    assert!(shortfall(end(f64::NAN, 1.0, 0.0), &under).is_infinite());
}
