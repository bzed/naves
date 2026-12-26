// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pipes where a small stream runs into the fill of a road (`naves_core::water::mouths`).

mod waterfix;

use std::collections::BTreeMap;

use naves_core::catalog::Pipe;
use naves_core::corridor::{Pt, WaterClass};
use naves_core::water::crossings::{ReachSpan, Spans};
use naves_core::water::levels::{Levels, water_levels};
use naves_core::water::mouths::{MOUTH_MAX_M, MOUTH_MIN_M, pipe_mouths};
use naves_core::water::network::FlowNetwork;
use waterfix::{grid, one_reach};

/// The pipe of the game: 2.46 m wide, 3.04 m long along z.
fn pipe() -> Pipe {
    Pipe {
        model: "pipe.p3d".to_string(),
        length: 3.04,
        diameter: 2.46,
        axis_x: false,
        bottom: -0.23,
    }
}

/// A stream eastwards along y = 200, its levels on level ground, and the span a road at x = 200 takes of it.
fn stream(class: WaterClass, bed_m: f64) -> (FlowNetwork, Levels, Spans) {
    let net = one_reach("w", class, bed_m, vec![(20.0, 200.0), (380.0, 200.0)]);
    let (levels, _) = water_levels(&net, &grid(4.0, 400.0, |_, _| 100.0));
    let spans = BTreeMap::from([("w".to_string(), vec![ReachSpan::left_out(174.0, 186.0)])]);
    (net, levels, spans)
}

/// The finished ground: the bed of the stream, 0.5 m under its water, and a fill `high` metres over the water with sides
/// of one in `run` that ends 8 m from the road's line.
fn fill(water: f64, high: f64, run: f64) -> impl Fn(Pt) -> f64 {
    move |p| {
        let off = (p.0 - 200.0).abs();
        (water + high - (off - 5.0).max(0.0) / run).max(water - 0.5)
    }
}

#[test]
fn a_stream_runs_into_a_high_fill_through_a_pipe_on_both_sides() {
    let (net, levels, spans) = stream(WaterClass::Stream, 3.0);
    let water = levels.reach_surface["w"][0].1;
    let ground = fill(water, 2.5, 1.0);
    let pipes = pipe_mouths(&net, &levels, &spans, &pipe(), &ground, &|_| true, &[]);
    assert!(pipes.len() >= 2, "{pipes:?}");
    let ids: std::collections::BTreeSet<_> = pipes.iter().map(|p| p.object.id.clone()).collect();
    assert_eq!(ids.len(), pipes.len());
    let (west, east): (Vec<_>, Vec<_>) = pipes.iter().partition(|p| p.object.x < 200.0);
    assert!(!west.is_empty() && !east.is_empty());
    for pipe_at in &pipes {
        let width = pipe_at.object.scale * 2.46;
        assert!(
            (MOUTH_MIN_M - 1e-9..=MOUTH_MAX_M + 1e-9).contains(&width),
            "{width}"
        );
        let bottom = pipe_at.height - 0.23 * pipe_at.object.scale;
        assert!(bottom < water && bottom + width > water + 0.4);
        // along the stream
        assert!((pipe_at.object.y - 200.0).abs() < 1e-6);
        assert!(pipe_at.object.yaw.cos().abs() < 1e-6);
    }
    // the outer end stands in the open water, the inner one is covered
    let half = |p: &&naves_core::culvert::PlacedPipe| p.object.scale * 3.04 / 2.0;
    let outer = west
        .iter()
        .map(|p| p.object.x - half(p))
        .fold(f64::MAX, f64::min);
    let inner = west
        .iter()
        .map(|p| p.object.x + half(p))
        .fold(f64::MIN, f64::max);
    assert!(ground((outer, 200.0)) < water);
    let top = west[0].height - 0.23 * west[0].object.scale + west[0].object.scale * 2.46;
    assert!(ground((inner, 200.0)) > top);
}

#[test]
fn a_low_or_a_flat_fill_gets_no_pipe_and_a_lower_one_a_narrower_pipe() {
    let (net, levels, spans) = stream(WaterClass::Stream, 3.0);
    let water = levels.reach_surface["w"][0].1;
    let of = |high: f64, run: f64| {
        pipe_mouths(
            &net,
            &levels,
            &spans,
            &pipe(),
            &fill(water, high, run),
            &|_| true,
            &[],
        )
    };
    assert_eq!(of(0.4, 1.0).len(), 0);
    assert_eq!(of(2.5, 8.0).len(), 0);
    let (high, low) = (of(2.5, 1.0), of(0.9, 1.0));
    assert_ne!(low.len(), 0);
    assert!(low[0].object.scale < high[0].object.scale);
}

#[test]
fn no_pipe_lies_where_one_does_or_where_no_culvert_is() {
    let (net, levels, spans) = stream(WaterClass::Stream, 3.0);
    let water = levels.reach_surface["w"][0].1;
    let ground = fill(water, 2.5, 1.0);
    let of = |net: &FlowNetwork, spans: &Spans, laid: &[Pt]| {
        pipe_mouths(net, &levels, spans, &pipe(), &ground, &|_| true, laid).len()
    };
    let both = of(&net, &spans, &[]);
    assert!(of(&net, &spans, &[(192.5, 200.0)]) < both);
    assert_eq!(of(&net, &Spans::new(), &[]), 0);
    // ground with no height
    let none = pipe_mouths(
        &net,
        &levels,
        &spans,
        &pipe(),
        &|_| f64::NAN,
        &|_| true,
        &[],
    );
    assert_eq!(none.len(), 0);
    let odd = Pipe {
        diameter: 0.0,
        ..pipe()
    };
    let odd = pipe_mouths(&net, &levels, &spans, &odd, &ground, &|_| true, &[]);
    assert_eq!(odd.len(), 0);
}

#[test]
fn no_pipe_lies_where_no_water_is_seen_before_the_fill() {
    let (net, levels, spans) = stream(WaterClass::Stream, 3.0);
    let water = levels.reach_surface["w"][0].1;
    let ground = fill(water, 2.5, 1.0);
    // the pieces west of the road end `short` metres before the fill comes up through the water
    let west = |short: f64| {
        let seen = move |p: Pt| p.0 > 200.0 || p.0 < 192.5 - short;
        let pipes = pipe_mouths(&net, &levels, &spans, &pipe(), &ground, &seen, &[]);
        assert!(pipes.iter().any(|p| p.object.x > 200.0));
        pipes.iter().any(|p| p.object.x < 200.0)
    };
    assert!(west(1.0));
    assert!(!west(6.0));
}

#[test]
fn a_river_that_the_ground_closes_runs_through_pipes_at_its_own_height() {
    let (net, levels, spans) = stream(WaterClass::River, 10.0);
    // the pieces of a river lie 0.6 m under its level
    let water = levels.reach_surface["w"][0].1 - 0.6;
    let ground = fill(water, 2.5, 1.0);
    let pipes = pipe_mouths(&net, &levels, &spans, &pipe(), &ground, &|_| true, &[]);
    let (west, east): (Vec<_>, Vec<_>) = pipes.iter().partition(|p| p.object.x < 200.0);
    assert!(!west.is_empty() && !east.is_empty(), "{pipes:?}");
    for pipe_at in &pipes {
        let bottom = pipe_at.height - 0.23 * pipe_at.object.scale;
        let width = pipe_at.object.scale * 2.46;
        assert!(
            bottom < water && bottom + width > water + 0.4,
            "{pipe_at:?}"
        );
    }
}

#[test]
fn a_river_runs_into_a_flatter_bank_than_a_stream() {
    for (class, bed_m, under, expected) in [
        (WaterClass::Stream, 4.0, 0.0, false),
        (WaterClass::River, 10.0, 0.6, true),
    ] {
        let (net, levels, spans) = stream(class, bed_m);
        let water = levels.reach_surface["w"][0].1 - under;
        let ground = fill(water, 1.0, 3.0);
        let pipes = pipe_mouths(&net, &levels, &spans, &pipe(), &ground, &|_| true, &[]);
        assert_eq!(!pipes.is_empty(), expected, "{class:?}: {pipes:?}");
    }
}

#[test]
fn no_row_of_pipes_lies_bare_on_a_flat_before_the_bank() {
    let (net, levels, spans) = stream(WaterClass::River, 10.0);
    let water = levels.reach_surface["w"][0].1 - 0.6;
    // 4.5 m of ground just over the water, and a wall behind it
    let ground = |p: Pt| {
        let off = (p.0 - 200.0).abs();
        water + (13.0 - off).clamp(-0.5, 0.15) + (8.5 - off).clamp(0.0, 0.5) * 6.0
    };
    let pipes = pipe_mouths(&net, &levels, &spans, &pipe(), &ground, &|_| true, &[]);
    assert_eq!(pipes, Vec::new());
}
