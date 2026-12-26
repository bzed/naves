// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What looks wrong beside the water that is laid (`naves_core::water::beside`): water that stands beside a road and above
//! it, and the edges of a lake that hang.

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::profile::RoadStrip;
use naves_core::water::beside::{
    HighRun, OPEN_END_STEP_M, hanging_edges, high_runs, left_out_beside, left_out_open_ends,
};
use naves_core::water::crossings::{ReachSpan, Spans};
use naves_core::water::wet::{Sheets, WaterSheet};
use waterfix::one_reach;

/// A road of 6 m at 100 m along y = 100, from x = 0 to x = 200.
fn road() -> RoadStrip {
    RoadStrip {
        slots: vec![0],
        joints: vec![(0.0, 100.0, 100.0), (200.0, 100.0, 100.0)],
        bridge: vec![false],
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: 3.0,
        rank: 5,
    }
}

/// A level sheet of the water `w` around `centre`.
fn sheet(centre: Pt, half: Pt, surface_m: f64) -> WaterSheet {
    WaterSheet {
        water: "w".to_string(),
        centre,
        along: (1.0, 0.0),
        half_length_m: half.0,
        half_width_m: half.1,
        surface_m,
        slope: 0.0,
        bank: 0.0,
    }
}

fn runs(strip: RoadStrip, sheets: &[WaterSheet], ground: &dyn Fn(Pt) -> f64) -> Vec<HighRun> {
    high_runs(&[strip], &Sheets::of(sheets), ground, &|_| false, 4.0)
}

#[test]
fn water_beside_a_road_and_above_it_is_told_where_no_bank_keeps_it_in() {
    let flat = |_: Pt| 100.0;
    // 20 m of water from 2 to 6 m beside the edge of the road, on its left
    let beside = |surface: f64| [sheet((100.0, 107.0), (10.0, 2.0), surface)];
    let found = runs(road(), &beside(101.2), &flat);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].water, "w");
    assert!((found[0].length_m - 20.0).abs() < 1e-6, "{found:?}");
    assert!((found[0].over_m - 1.2).abs() < 1e-6, "{found:?}");
    assert_eq!(found[0].places["w"].len(), 20);
    // as high as the road, or a little above it, is what a stream beside a road does
    assert_eq!(runs(road(), &beside(100.4), &flat), []);
    // on the right as well
    let right = [sheet((100.0, 93.0), (10.0, 2.0), 101.2)];
    assert_eq!(runs(road(), &right, &flat).len(), 1);
    // a bank higher than the water keeps it in, one that is lower does not
    let bank = |top: f64| {
        move |p: Pt| {
            if (104.0..105.0).contains(&p.1) {
                top
            } else {
                100.0
            }
        }
    };
    assert_eq!(runs(road(), &beside(101.2), &bank(101.3)), []);
    assert_eq!(runs(road(), &beside(101.2), &bank(101.0)).len(), 1);
    // water further off than a cell is no water beside the road, nor is water in the ground
    let far = [sheet((100.0, 110.0), (10.0, 2.0), 101.2)];
    assert_eq!(runs(road(), &far, &flat), []);
    assert_eq!(
        runs(road(), &beside(101.2), &|p| if p.1 > 104.0 {
            102.0
        } else {
            100.0
        }),
        []
    );
    // a bridge has none beside it, and a ford is spared
    let mut bridge = road();
    bridge.bridge = vec![true];
    assert_eq!(runs(bridge, &beside(101.2), &flat), []);
    let sheets = beside(101.2);
    let spared = high_runs(&[road()], &Sheets::of(&sheets), &flat, &|_| true, 4.0);
    assert_eq!(spared, []);
}

#[test]
fn water_past_the_end_of_a_road_and_above_it_is_told() {
    let flat = |_: Pt| 100.0;
    // straight on past the end at x = 200, before the start at x = 0, and round a corner
    for centre in [(202.5, 100.0), (-2.5, 100.0), (202.0, 105.0)] {
        let water = |surface| [sheet(centre, (1.0, 1.0), surface)];
        let found = runs(road(), &water(101.2), &flat);
        assert_eq!(found.len(), 1, "{centre:?}: {found:?}");
        assert!((found[0].over_m - 1.2).abs() < 1e-6, "{found:?}");
        let end = if centre.0 > 100.0 { 200.0 } else { 0.0 };
        assert!((found[0].at.0 - end).abs() < 1e-6, "{found:?}");
        assert_eq!(runs(road(), &water(100.4), &flat), [], "{centre:?}");
    }
    // further off than a cell, behind a bank and at a ford it is none
    let ahead = [sheet((202.5, 100.0), (1.0, 1.0), 101.2)];
    let far = [sheet((206.0, 100.0), (1.0, 1.0), 101.2)];
    assert_eq!(runs(road(), &far, &flat), []);
    let bank = |p: Pt| if p.0 > 200.4 { 101.3 } else { 100.0 };
    assert_eq!(runs(road(), &ahead, &bank), []);
    let spared = high_runs(&[road()], &Sheets::of(&ahead), &flat, &|_| true, 4.0);
    assert_eq!(spared, []);
    // a bridge is a gap in the road, and water stands past the road at either side of it
    let mut gap = road();
    gap.slots = vec![0, 0, 0];
    gap.joints = [0.0, 80.0, 120.0, 200.0]
        .map(|x| (x, 100.0, 100.0))
        .to_vec();
    gap.bridge = vec![false, true, false];
    for x in [82.0, 118.0] {
        let found = runs(gap.clone(), &[sheet((x, 100.0), (1.0, 1.0), 101.2)], &flat);
        assert_eq!(found.len(), 1, "{x}: {found:?}");
    }
    let middle = [sheet((100.0, 100.0), (1.0, 1.0), 101.2)];
    assert_eq!(runs(gap, &middle, &flat), []);
}

#[test]
fn the_reach_is_left_out_where_its_water_stands_high_beside_a_road() {
    let net = one_reach(
        "w",
        WaterClass::Stream,
        2.0,
        vec![(20.0, 107.0), (180.0, 107.0)],
    );
    let high = |from: f64, to: f64| {
        sheet(
            (f64::midpoint(from, to), 107.0),
            ((to - from) / 2.0, 2.0),
            102.0,
        )
    };
    let flat = |_: Pt| 100.0;
    let old = Spans::from([("w".to_string(), vec![ReachSpan::left_out(150.0, 155.0)])]);
    // two places 4 m apart go together, one 40 m further is a span of its own
    let sheets = [high(40.0, 50.0), high(54.0, 60.0), high(100.0, 104.0)];
    let found = runs(road(), &sheets, &flat);
    let spans = left_out_beside(&net, &old, &found).expect("something to leave out");
    let parts: Vec<(f64, f64)> = spans["w"].iter().map(|s| (s.from_m, s.to_m)).collect();
    assert_eq!(parts.len(), 3, "{parts:?}");
    for ((from, to), (a, b)) in parts
        .iter()
        .zip([(20.0, 40.0), (80.0, 84.0), (150.0, 155.0)])
    {
        assert!((from - a).abs() < 1.6 && (to - b).abs() < 1.6, "{parts:?}");
    }
    // where a piece reaches past the end of a stretch that is left out, the stretch grows
    let past = runs(road(), &[high(170.0, 172.0)], &flat);
    let more = left_out_beside(&net, &old, &past).expect("something to leave out");
    let ends = more["w"]
        .iter()
        .fold((f64::INFINITY, 0.0_f64), |(from, to), s| {
            (from.min(s.from_m), to.max(s.to_m))
        });
    assert!(ends.0 < 148.0 && ends.1 > 157.0, "{ends:?}");
    // the water of a lake is no reach's, and nothing high leaves nothing out
    let mut lake = sheets.clone();
    for sheet in &mut lake {
        sheet.water = "pond".to_string();
    }
    let of_lake = runs(road(), &lake, &flat);
    assert!(!of_lake.is_empty(), "the lake stands above no road");
    assert_eq!(left_out_beside(&net, &old, &of_lake), None);
    assert_eq!(left_out_beside(&net, &BTreeMap::new(), &[]), None);
}

#[test]
fn a_stretch_grows_where_the_water_beside_it_ends_in_the_air() {
    // the stream runs to the east; 60 to 80 m of it are left out, with ground 2 m down from 52 m to 70 m
    let net = one_reach(
        "w",
        WaterClass::Stream,
        2.0,
        vec![(0.0, 107.0), (200.0, 107.0)],
    );
    let spans = Spans::from([("w".to_string(), vec![ReachSpan::left_out(60.0, 80.0)])]);
    let ground = |p: Pt| {
        if (52.0..70.0).contains(&p.0) {
            98.0
        } else {
            100.0
        }
    };
    let laid = |from: f64, to: f64| {
        sheet(
            (f64::midpoint(from, to), 107.0),
            ((to - from) / 2.0, 2.0),
            100.1,
        )
    };
    let after = laid(80.0, 100.0);
    let grown = left_out_open_ends(&net, &spans, &[laid(40.0, 60.0), after.clone()], &ground)
        .expect("an open end");
    let parts: Vec<(f64, f64)> = grown["w"].iter().map(|s| (s.from_m, s.to_m)).collect();
    assert_eq!(parts, [(60.0 - OPEN_END_STEP_M, 60.0), (60.0, 80.0)]);
    // the sheet may be laid against the way of the water
    let mut turned = laid(40.0, 60.0);
    turned.along = (-1.0, 0.0);
    assert!(left_out_open_ends(&net, &spans, &[turned, after.clone()], &ground).is_some());
    // a river keeps its water
    let mut river = net.clone();
    river.reaches[0].class = WaterClass::River;
    let open = [laid(40.0, 60.0), after.clone()];
    assert_eq!(left_out_open_ends(&river, &spans, &open, &ground), None);
    // an end on the ground is none, nor one that other water hides, nor water far from the stretch
    let short = Spans::from([("w".to_string(), vec![ReachSpan::left_out(50.0, 80.0)])]);
    assert_eq!(
        left_out_open_ends(&net, &short, &[laid(30.0, 50.0), after.clone()], &ground),
        None
    );
    let mut lake = laid(58.0, 75.0);
    lake.water = "pond".to_string();
    assert_eq!(
        left_out_open_ends(
            &net,
            &spans,
            &[laid(40.0, 60.0), after.clone(), lake],
            &ground
        ),
        None
    );
    let far = |p: Pt| if p.0 < 60.0 { 98.0 } else { 100.0 };
    assert_eq!(
        left_out_open_ends(&net, &spans, &[laid(10.0, 30.0), after], &far),
        None
    );
}

#[test]
fn the_end_of_a_streambed_is_read_with_its_tilt_to_the_side() {
    // the stream runs to the east; 60 to 80 m of it are left out, and its last piece ends there 0.6 m over the ground in its
    // middle, tilted sideways by 40 %: 0.8 m up at the one side and down at the other
    let net = one_reach(
        "w",
        WaterClass::Stream,
        2.0,
        vec![(0.0, 107.0), (200.0, 107.0)],
    );
    let spans = Spans::from([("w".to_string(), vec![ReachSpan::left_out(60.0, 80.0)])]);
    let bed = |bank: f64| {
        let mut sheet = sheet((50.0, 107.0), (10.0, 2.0), 100.6);
        sheet.bank = bank;
        sheet
    };
    let level = |_: Pt| 100.0;
    let grows = |bank: f64, ground: &dyn Fn(Pt) -> f64| {
        left_out_open_ends(&net, &spans, &[bed(bank)], ground).is_some()
    };
    assert!(!grows(0.0, &level), "0.6 m is no open end");
    for bank in [0.4, -0.4] {
        assert!(grows(bank, &level), "one side stands 1.4 m over the ground");
        // ground that is tilted as the piece lies 0.6 m under all of it
        let along = move |p: Pt| 100.0 - (p.1 - 107.0) * bank;
        assert!(!grows(bank, &along), "tilted by {bank} with its ground");
        let against = move |p: Pt| 100.0 + (p.1 - 107.0) * bank;
        assert!(grows(bank, &against), "tilted by {bank} against its ground");
    }
}

#[test]
fn an_edge_of_a_lake_hangs_where_no_ground_and_no_other_water_meets_it() {
    // ground at the water's height but for the east, where it falls away by 1 in 2
    let ground = |p: Pt| {
        if p.0 > 100.0 {
            100.0 - (p.0 - 100.0) / 2.0
        } else {
            100.1
        }
    };
    let is_lake = |water: &str| water == "w";
    let square = |x: f64| sheet((x, 100.0), (5.0, 5.0), 100.0);
    assert_eq!(hanging_edges(&[square(90.0)], &is_lake, &ground), []);
    let found = hanging_edges(&[square(97.0)], &is_lake, &ground);
    // the whole east side at 1 m, and what of the other two lies past x = 100.1 (the ground 5 cm down)
    assert!((found[0].hang_m - 1.0).abs() < 1e-6, "{found:?}");
    let metres: f64 = found.iter().map(|edge| edge.length_m).sum();
    assert!((metres - 13.8).abs() < 1.6, "{metres}: {found:?}");
    // a square beside it takes the edge over, a lower one does not
    let found = hanging_edges(&[square(97.0), square(106.0)], &is_lake, &ground);
    assert!(
        found
            .iter()
            .all(|edge| (edge.at.0 - 102.0).abs() > 0.1 || (edge.at.1 - 100.0).abs() > 4.9),
        "{found:?}"
    );
    let mut low = square(106.0);
    low.surface_m = 99.0;
    let found = hanging_edges(&[square(97.0), low], &is_lake, &ground);
    assert!(
        found.iter().any(|edge| (edge.at.0 - 102.0).abs() < 0.1),
        "{found:?}"
    );
    // a reach's sheet is no lake, and ground that is no number is none
    assert_eq!(hanging_edges(&[square(97.0)], &|_| false, &ground), []);
    assert_eq!(hanging_edges(&[square(97.0)], &is_lake, &|_| f64::NAN), []);
}
