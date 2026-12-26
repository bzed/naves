// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How far the square end of a road shows beyond the road it ends under.

use naves_core::catalog::Family;
use naves_core::overlay_end::{
    CAP_OVER_TOLERATED_M, CapAnchor, CapShape, END_REACH_M, EndUnder, MAX_FIT_DEPTHS, MIN_UNDER_M,
    RETRY_DEPTH_STEP_M, best_cap_depth, best_line_depth, candidate_depths, cap_along, cap_anchor,
    cap_fade_reach, cap_fits, cap_miss, cap_visible_m, default_depth, exposure, exposure_cap,
    fade_reach, fit_depths, meeting_angle_deg, shortfall, surfaces_look_alike,
};
use naves_core::roadfit::Pose;

fn straight(top_half: f64) -> EndUnder {
    EndUnder {
        top: vec![(-50.0, 0.0), (50.0, 0.0)],
        top_half,
        top_family: None,
        top_look: naves_core::catalog::RoadLook::Own,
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
        top_family: None,
        top_look: naves_core::catalog::RoadLook::Own,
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
        top_family: None,
        top_look: naves_core::catalog::RoadLook::Own,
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

// ---- the end cap the maps end a road with ----

/// The cap of `family`, 6.25 m long as every cap of the game is.
fn cap_of(family: Family) -> CapShape {
    CapShape::of(family, 6.25)
}

/// How far the anchor point of a cap of `family` whose opaque edge is at `join` goes from the centre line of the
/// road `under`.
#[expect(
    clippy::expect_used,
    reason = "test helper: a case that cannot be measured is a broken test"
)]
fn anchor_reach(family: Family, join: Pose, along: f64, under: &EndUnder) -> f64 {
    let cap = cap_of(family);
    let anchor = cap_along(join, cap.anchor_m(), along);
    fade_reach(anchor, under).expect("the anchor lies beside the road")
}

#[test]
fn every_cap_says_what_places_it_and_how_far_its_road_is_visible() {
    // the measured lines (see `cap_visible_m`): the city and asphalt caps fade early along their length, the dirt
    // and gravel ones late, which is what the maintainer saw in the game
    for family in Family::ALL {
        let cap = cap_of(family);
        assert!(cap.visible_m > 0.5 && cap.visible_m < cap.len, "{family:?}");
        let by = cap_anchor(family);
        assert_eq!(by, cap.by, "{family:?}");
        let want = if by == CapAnchor::Visible {
            cap.visible_m
        } else {
            cap.len
        };
        assert!((cap.anchor_m() - want).abs() < 1e-9, "{family:?}");
    }
    assert_eq!(cap_anchor(Family::Asf1), CapAnchor::Visible);
    assert_eq!(cap_anchor(Family::Asf2), CapAnchor::Visible);
    assert_eq!(cap_anchor(Family::Asf3), CapAnchor::Visible);
    assert_eq!(cap_anchor(Family::City), CapAnchor::Visible);
    assert_eq!(cap_anchor(Family::Grav), CapAnchor::Faded);
    assert_eq!(cap_anchor(Family::Mud), CapAnchor::Faded);
    // the street cap fades soonest, the gravel one last
    assert!(
        cap_visible_m(Family::City) < cap_visible_m(Family::Grav),
        "{} {}",
        cap_visible_m(Family::City),
        cap_visible_m(Family::Grav)
    );
    assert!(cap_visible_m(Family::City) < cap_visible_m(Family::Mud));
}

#[test]
fn the_faded_edge_of_a_dirt_or_gravel_cap_goes_a_bit_inside_the_near_edge() {
    // 0.45 of the half width, and never past the centre line or the near edge: the place of the maps, kept for the
    // caps that fade out over their whole length
    assert!((cap_fade_reach(2.5) - 1.125).abs() < 1e-9);
    assert!((cap_fade_reach(0.0)).abs() < 1e-9);
    assert!((cap_fade_reach(-3.0)).abs() < 1e-9);
    assert!((cap_fade_reach(f64::NAN)).abs() < 1e-9);
    for half in [0.1, 1.0, 5.0, 100.0] {
        let reach = cap_fade_reach(half);
        assert!(reach > 0.0 && reach <= half, "{half}: {reach}");
    }
}

#[test]
fn a_cap_runs_on_from_its_opaque_edge() {
    // a road heading north: its cap at the end goes on ahead, one at the start lies behind
    let join = end(0.0, 7.0, 0.0);
    let ahead = cap_along(join, 6.25, 1.0);
    assert!(
        ahead.x.abs() < 1e-9 && (ahead.y - 13.25).abs() < 1e-9,
        "{ahead:?}"
    );
    let behind = cap_along(join, 6.25, -1.0);
    assert!(
        behind.y < join.y && (behind.y - 0.75).abs() < 1e-9,
        "{behind:?}"
    );
}

#[test]
fn the_visible_line_of_a_cap_is_placed_just_inside_the_road_it_ends_on() {
    // a motorway cap (visible line 3.39 m along it) on a motorway (half 6): the line goes 0.5 m inside that road's
    // near edge, 5.5 m from its centre line, so the opaque edge is cut 5.5 + 3.39 m from the crossing; the search
    // steps 0.1 m, so it lands within a step of it
    let under = straight(6.0);
    let cap = cap_of(Family::Asf1);
    let (miss, depth) =
        best_cap_depth(20.0, cap, 1.0, &under, from_the_north).expect("nothing searched");
    assert!((depth - 8.89).abs() < 0.1, "{depth}");
    assert!(miss < 0.1, "{miss}");
    let join = from_the_north(depth);
    assert!((anchor_reach(Family::Asf1, join, 1.0, &under) - 5.5).abs() < 0.1);
    assert!(cap_fits(join, cap, 1.0, &under));
}

#[test]
fn a_wide_cap_on_a_narrow_road_still_reaches_it() {
    // a street cap (visible 1.97, 6.25 long) on a dirt track (half 2.5): its visible line goes 0.5 m inside the near
    // edge, 2.0 m from the centre line, so the opaque edge is cut 2.0 + 1.97 m from the crossing, and its fully faded
    // end lies 6.25 − 1.97 − 2.0 = 2.28 m past the centre line, still on the track
    let under = straight(2.5);
    let cap = cap_of(Family::City);
    let (miss, depth) =
        best_cap_depth(20.0, cap, 1.0, &under, from_the_north).expect("nothing searched");
    assert!((depth - 3.97).abs() < 0.1, "{depth}");
    assert!(miss < 0.1, "{miss}");
    let join = from_the_north(depth);
    let reach = anchor_reach(Family::City, join, 1.0, &under);
    assert!((reach - 2.0).abs() < 0.1, "{reach}");
    assert!(cap_fits(join, cap, 1.0, &under));
    // and the cap's fully faded end does not go past the track's far edge
    let faded = cap_along(join, cap.len, 1.0);
    let end = fade_reach(faded, &under).expect("the faded end lies beside the road");
    assert!(end <= 2.5 + CAP_OVER_TOLERATED_M, "{end}");
}

#[test]
fn a_cap_longer_than_the_road_is_wide_keeps_its_faded_end_on_it() {
    // a street cap on a track of half 1.8: 0.5 m inside the near edge would be 1.3 m from the centre line, but then
    // its faded end lay 6.25 − 1.97 − 1.3 = 2.98 m past it, beyond the far edge. The visible line stops where the
    // cap's end just reaches that edge, 6.25 − 1.97 − 1.8 = 2.48 m from the centre line: at the near edge itself
    let under = straight(1.8);
    let cap = cap_of(Family::City);
    let (_, depth) =
        best_cap_depth(20.0, cap, 1.0, &under, from_the_north).expect("nothing searched");
    let join = from_the_north(depth);
    let faded = cap_along(join, cap.len, 1.0);
    let end = fade_reach(faded, &under).expect("the faded end lies beside the road");
    assert!(end <= 1.8 + CAP_OVER_TOLERATED_M, "{end}");
}

#[test]
fn the_faded_edge_places_the_caps_of_the_dirt_and_gravel_roads() {
    // a gravel cap ends 0.45 of the half width from the centre line, as the maps have it: 1.35 m under a gravel road
    // (half 3), so its opaque edge is cut 6.25 + 1.35 m from the crossing
    let under = straight(3.0);
    let cap = cap_of(Family::Grav);
    let (miss, depth) =
        best_cap_depth(20.0, cap, 1.0, &under, from_the_north).expect("nothing searched");
    assert!((depth - 7.6).abs() < 0.1, "{depth}");
    assert!(miss < 0.1, "{miss}");
    let join = from_the_north(depth);
    let reach = anchor_reach(Family::Grav, join, 1.0, &under);
    assert!((reach - 1.35).abs() < 0.1, "{reach}");
    assert!(cap_fits(join, cap, 1.0, &under));
}

#[test]
fn a_cap_at_the_start_of_a_run_lies_behind_it() {
    // the same cap, counted forwards: its opaque edge is cut the same depth from the crossing and its visible line
    // lies behind it
    let under = straight(4.5);
    let cap = cap_of(Family::Asf2);
    let away = |d: f64| end(0.0, d, 0.0);
    let (miss, depth) = best_cap_depth(20.0, cap, -1.0, &under, away).expect("nothing searched");
    // 0.5 m inside the near edge: 4.0 m from the centre line, plus the cap's 2.30 m
    assert!((depth - 6.30).abs() < 0.1, "{depth}");
    assert!(miss < 0.1, "{miss}");
    let join = away(depth);
    let reach = anchor_reach(Family::Asf2, join, -1.0, &under);
    assert!((reach - 4.0).abs() < 0.1, "{reach}");
    assert!(cap_fits(join, cap, -1.0, &under));
    // the search has nothing for a bound it cannot sweep
    for most in [f64::NAN, f64::INFINITY, MIN_UNDER_M / 2.0, -1.0] {
        assert!(
            best_cap_depth(most, cap, 1.0, &under, from_the_north).is_none(),
            "{most}"
        );
    }
}

#[test]
fn a_cap_whose_visible_line_never_reaches_the_road_is_no_cap() {
    // the cap placed 12 m from the road that runs on: its visible line is 10 m off, far outside the band
    let under = straight(2.5);
    let cap = cap_of(Family::City);
    assert!(!cap_fits(from_the_north(12.0), cap, 1.0, &under));
    assert!(
        !cap_miss(from_the_north(12.0), cap, 1.0, &under).is_finite() || {
            cap_miss(from_the_north(12.0), cap, 1.0, &under) > 5.0
        }
    );
    // one of which the visible line lies past the centre line is no cap either, and one that cannot be measured is
    // no cap and no miss
    assert!(!cap_fits(from_the_north(-4.0), cap, 1.0, &under));
    let nowhere = EndUnder {
        top: vec![(0.0, 0.0)],
        top_half: 2.5,
        top_family: None,
        top_look: naves_core::catalog::RoadLook::Own,
    };
    assert!(!cap_fits(from_the_north(3.0), cap, 1.0, &nowhere));
    assert!(cap_miss(from_the_north(3.0), cap, 1.0, &nowhere).is_infinite());
}

#[test]
fn surfaces_of_the_same_colour_look_alike() {
    // the town street and asphalt 1 are the same grey; asphalt 3 is warmer, gravel and dirt brown
    assert!(surfaces_look_alike(Family::City, Family::City));
    assert!(surfaces_look_alike(Family::City, Family::Asf1));
    assert!(surfaces_look_alike(Family::Grav, Family::Mud));
    assert!(!surfaces_look_alike(Family::City, Family::Asf3));
    assert!(!surfaces_look_alike(Family::Asf2, Family::Asf3));
    assert!(!surfaces_look_alike(Family::City, Family::Grav));
}

#[test]
fn a_cap_goes_deep_under_a_road_that_looks_like_its_own() {
    // a street cap (visible 1.97) on a road of half 3.5: under the same grey surface its visible line goes to the
    // middle of the band inside the edge, (3.5 − 1) / 2 = 1.25 m from the centre line, where the half-faded part
    // blends in; under asphalt 3, whose colour differs, it stays 0.5 m inside the near edge, 3.0 m from the centre
    // line, so that no half-faded strip lies across that road; and so where the surface is not known
    for (top_family, wanted) in [
        (Some(Family::Asf1), 1.25),
        (Some(Family::City), 1.25),
        (Some(Family::Asf3), 3.0),
        (None, 3.0),
    ] {
        let under = EndUnder {
            top_family,
            top_look: naves_core::catalog::RoadLook::Own,
            ..straight(3.5)
        };
        let cap = cap_of(Family::City);
        let (miss, depth) =
            best_cap_depth(20.0, cap, 1.0, &under, from_the_north).expect("nothing searched");
        assert!(miss < 0.1, "{top_family:?}: {miss}");
        assert!(
            (depth - (wanted + 1.97)).abs() < 0.1,
            "{top_family:?}: {depth}"
        );
        let join = from_the_north(depth);
        let reach = anchor_reach(Family::City, join, 1.0, &under);
        assert!((reach - wanted).abs() < 0.1, "{top_family:?}: {reach}");
        assert!(cap_fits(join, cap, 1.0, &under));
    }
}

#[test]
fn the_depth_of_a_cap_is_not_searched_past_where_the_road_has_left_the_one_above() {
    // a loop that ends under its own beginning: it leaves the road above and comes back to it 40 m further on, where
    // a cap would lie exactly right. A cap there would cut the whole loop off.
    let under = straight(2.5);
    let cap = cap_of(Family::City);
    let looped = |depth: f64| match depth {
        d if d < 3.0 => from_the_north(d),
        d if d < 40.0 => from_the_north(d),
        d if d < 44.0 => from_the_north(3.97),
        d => from_the_north(d),
    };
    let straight_line = best_cap_depth(20.0, cap, 1.0, &under, from_the_north).expect("searched");
    let found = best_cap_depth(80.0, cap, 1.0, &under, looped).expect("searched");
    assert!((found.1 - straight_line.1).abs() < 1e-9, "{found:?}");

    // and where the loop leaves before the best place, the depth stays short of it
    let early = |depth: f64| match depth {
        d if d < 2.0 => from_the_north(d),
        d if d < 40.0 => from_the_north(d + 20.0),
        _ => from_the_north(3.97),
    };
    let found = best_cap_depth(80.0, cap, 1.0, &under, early).expect("searched");
    assert!(found.1 < 2.0, "{found:?}");
}
