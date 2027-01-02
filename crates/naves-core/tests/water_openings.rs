// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A river runs on under a bridge and between roads where the ground can be opened without a hole in a road.

mod waterfix;

use std::collections::BTreeMap;

use naves_core::bridgeground::BridgeSpan;
use naves_core::catalog::{PartShape, Slab};
use naves_core::corridor::{Channel, Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::profile::RoadStrip;
use naves_core::water::BANK_FREEBOARD_M;
use naves_core::water::crossings::Part;
use naves_core::water::levels::Levels;
use naves_core::water::network::{FlowNetwork, NodeRef};
use naves_core::water::openings::{Built, Closed, closed_rivers, open_rivers};
use waterfix::{grid, one_reach};

const ROAD: f64 = 100.0;
/// The level of the river: its water lies 0.6 m under it.
const SURFACE: f64 = 98.6;

fn strip(joints: &[(f64, f64, f64)], bridge: &[bool]) -> RoadStrip {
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

/// A river from west to east along y = `line`, its water at 98 m.
fn river(line: f64) -> (FlowNetwork, Levels) {
    let net = one_reach(
        "1#0",
        WaterClass::River,
        10.0,
        vec![(100.0, line), (300.0, line)],
    );
    let levels = Levels {
        reach_surface: BTreeMap::from([("1#0".to_owned(), vec![(0.0, SURFACE), (200.0, SURFACE)])]),
        ..Levels::default()
    };
    (net, levels)
}

/// A road along x = 200 with a deck from y = `south` to `north`.
fn bridge(south: f64, north: f64) -> (Vec<RoadStrip>, Vec<BridgeSpan>) {
    let road = strip(
        &[
            (200.0, 100.0, ROAD),
            (200.0, south, ROAD),
            (200.0, north, ROAD),
            (200.0, 300.0, ROAD),
        ],
        &[false, true, false],
    );
    let span = BridgeSpan {
        stretch: "deck".to_string(),
        first: (200.0, south, ROAD),
        second: (200.0, north, ROAD),
        shape: PartShape::level(north - south, 1.0, 4.0),
        own_strips: vec![0],
    };
    (vec![road], vec![span])
}

/// A channel along y = 200 that a fill of 16 m closes at x = 200.
fn filled() -> Heightmap {
    grid(4.0, 400.0, |x, y| {
        if (y - 200.0).abs() < 7.0 && (x - 200.0).abs() > 7.0 {
            96.0
        } else {
            ROAD
        }
    })
}

fn closed(net: &FlowNetwork, levels: &Levels, ground: &Heightmap) -> Vec<Closed> {
    closed_rivers(net, levels, &[], 400.0, &|p: Pt, surface| {
        ground.sample_game(p.0, p.1) < surface - 0.03
    })
}

/// The deepest the ground lies under the carriageway of the road along x = 200, off a deck from `south` to `north`.
fn sag(ground: &Heightmap, south: f64, north: f64) -> f64 {
    let mut worst = 0.0_f64;
    for k in 0..=800 {
        let y = 160.0 + f64::from(k) * 0.1;
        if y > south && y < north {
            continue;
        }
        for x in [197.0, 198.5, 200.0, 201.5, 203.0] {
            worst = worst.max(ROAD - ground.sample_game(x, y));
        }
    }
    worst
}

#[test]
fn a_river_that_the_fill_closes_under_a_bridge_is_opened() {
    let (net, levels) = river(200.0);
    let before = filled();
    let found = closed(&net, &levels, &before);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        (found[0].at.0 - 200.0).abs() < 3.0 && found[0].to_m - found[0].from_m > 8.0,
        "{found:?}"
    );
    let (roads, decks) = bridge(195.0, 205.0);
    let built = Built {
        roads: &roads,
        rails: &[],
        decks: &decks,
        slab: None,
    };
    let mut ground = before.clone();
    let dug = open_rivers(&mut ground, &net, &levels, &[], &built, &|_| false).dug;
    assert!(!dug.is_empty());
    assert_eq!(closed(&net, &levels, &ground), []);
    assert!(
        sag(&ground, 195.0, 205.0) <= 0.3 + 1e-6,
        "{}",
        sag(&ground, 195.0, 205.0)
    );
    for (vertex, (old, new)) in before.h.iter().zip(&ground.h).enumerate() {
        assert!(
            new <= old && (new < old) == dug.contains(&vertex),
            "vertex {vertex}"
        );
    }
}

#[test]
fn a_river_is_led_through_the_opening_beside_its_line() {
    // the middle of the opening is 5 m north of the line
    let (net, levels) = river(200.0);
    let (roads, decks) = bridge(199.0, 212.0);
    let mut ground = grid(4.0, 400.0, |x, y| {
        if (y - 200.0).abs() < 9.0 && (x - 200.0).abs() > 7.0 {
            96.0
        } else {
            ROAD
        }
    });
    let built = Built {
        roads: &roads,
        rails: &[],
        decks: &decks,
        slab: None,
    };
    let _ = open_rivers(&mut ground, &net, &levels, &[], &built, &|_| false);
    assert_eq!(closed(&net, &levels, &ground), []);
    assert!(sag(&ground, 199.0, 212.0) <= 0.3 + 1e-6);
}

#[test]
fn nothing_is_dug_where_the_road_would_get_a_hole_or_the_ground_is_not_free() {
    let (net, levels) = river(200.0);
    let across = |deck: (f64, f64)| bridge(deck.0, deck.1);
    let track = [strip(
        &[(150.0, 200.0, ROAD), (250.0, 200.0, ROAD)],
        &[false],
    )];
    for (name, deck, rails, held) in [
        ("a deck shorter than a cell", (198.0, 201.0), &[][..], false),
        ("a track in the way", (195.0, 205.0), &track[..], false),
        ("ground shaped by hand", (195.0, 205.0), &[][..], true),
    ] {
        let (roads, decks) = across(deck);
        let built = Built {
            roads: &roads,
            rails,
            decks: &decks,
            slab: None,
        };
        let mut ground = filled();
        let dug = open_rivers(&mut ground, &net, &levels, &[], &built, &|_| held).dug;
        assert!(
            dug.is_empty(),
            "{name}: {:?}",
            dug.iter()
                .map(|v| (v % 101 * 4, v / 101 * 4))
                .collect::<Vec<_>>()
        );
        assert_eq!(ground, filled(), "{name}");
    }
}

#[test]
fn a_fill_over_the_place_where_two_reaches_meet_is_one_closed_place() {
    let (mut net, mut levels) = river(200.0);
    let mut below = net.reaches[0].clone();
    net.reaches[0].points = vec![(100.0, 200.0), (200.0, 200.0)];
    net.reaches[0].downstream = Some(NodeRef::Reach("2#0".to_owned(), 0.0));
    below.id = "2#0".to_owned();
    below.points = vec![(200.0, 200.0), (300.0, 200.0)];
    net.reaches.push(below);
    levels
        .reach_surface
        .insert("2#0".to_owned(), vec![(0.0, SURFACE), (100.0, SURFACE)]);
    let (roads, decks) = bridge(195.0, 205.0);
    let built = Built {
        roads: &roads,
        rails: &[],
        decks: &decks,
        slab: None,
    };
    let mut ground = filled();
    assert_eq!(
        closed(&net, &levels, &ground).len(),
        2,
        "told for each reach"
    );
    let _ = open_rivers(&mut ground, &net, &levels, &[], &built, &|_| false);
    assert_eq!(closed(&net, &levels, &ground), []);
}

#[test]
fn two_bridged_parts_of_a_stream_are_two_closed_places() {
    let (mut net, levels) = river(200.0);
    net.reaches[0].class = WaterClass::Stream;
    let part = |from_m: f64, to_m: f64| Part {
        reach: "1#0".to_owned(),
        from_m,
        to_m,
    };
    // closed from 68 to 72 m and from 128 to 132 m, and open between them, where no part lies
    let wet = |p: Pt, _: f64| {
        let along = p.0 - 100.0;
        (along - 70.0).abs() > 2.0 && (along - 130.0).abs() > 2.0
    };
    let parts = [part(30.0, 70.0), part(130.0, 170.0)];
    let found = closed_rivers(&net, &levels, &parts, 400.0, &wet);
    let spans: Vec<(f64, f64)> = found.iter().map(|c| (c.from_m, c.to_m)).collect();
    assert_eq!(spans, [(68.0, 70.0), (130.0, 132.0)]);
}

/// The slab of the game's panels.
#[test]
fn a_stream_is_opened_where_it_is_bridged_and_no_deeper_than_its_bed() {
    let (mut net, mut levels) = river(200.0);
    net.reaches[0].class = WaterClass::Stream;
    net.reaches[0].channel = Channel::of(WaterClass::Stream, None);
    // the water of a stream is drawn at its level
    levels
        .reach_surface
        .insert("1#0".to_owned(), vec![(0.0, 98.0), (200.0, 98.0)]);
    let (roads, decks) = bridge(195.0, 205.0);
    let built = Built {
        roads: &roads,
        rails: &[],
        decks: &decks,
        slab: None,
    };
    let under = |from_m: f64, to_m: f64| {
        vec![Part {
            reach: "1#0".to_owned(),
            from_m,
            to_m,
        }]
    };
    for (parts, opens) in [
        (Vec::new(), false),
        (under(10.0, 50.0), false),
        (under(80.0, 120.0), true),
    ] {
        let mut ground = filled();
        let wet = |ground: &Heightmap| {
            let ground = ground.clone();
            move |p: Pt, surface: f64| ground.sample_game(p.0, p.1) < surface - 0.03
        };
        let all = under(0.0, 200.0);
        assert_eq!(
            closed_rivers(&net, &levels, &all, 400.0, &wet(&ground)).len(),
            1
        );
        let dug = open_rivers(&mut ground, &net, &levels, &parts, &built, &|_| false).dug;
        assert_eq!(!dug.is_empty(), opens, "{parts:?}");
        let left = closed_rivers(&net, &levels, &all, 400.0, &wet(&ground));
        assert_eq!(left.is_empty(), opens, "{parts:?}: {left:?}");
        let depth = net.reaches[0].channel.depth_m - BANK_FREEBOARD_M;
        for vertex in dug {
            assert!(f64::from(ground.h[vertex]) >= 98.0 - depth - 1e-3);
        }
    }
}

fn slab() -> Slab {
    Slab {
        model: "slab.p3d".to_owned(),
        along: 3.0,
        across: 6.0,
        along_x: false,
        top: 0.1,
        thickness: 0.25,
    }
}

#[test]
fn slabs_carry_the_road_before_a_deck_that_is_too_short() {
    let (net, levels) = river(200.0);
    let (roads, decks) = bridge(198.0, 201.0);
    let slab = slab();
    let track = [strip(
        &[(150.0, 200.0, ROAD), (250.0, 200.0, ROAD)],
        &[false],
    )];
    let open = |rails: &[RoadStrip]| {
        let built = Built {
            roads: &roads,
            rails,
            decks: &decks,
            slab: Some(&slab),
        };
        let mut ground = filled();
        let opened = open_rivers(&mut ground, &net, &levels, &[], &built, &|_| false);
        (ground, opened)
    };
    let (ground, opened) = open(&[]);
    assert_eq!(closed(&net, &levels, &ground), []);
    assert!(
        (1..=3).contains(&opened.aprons.len()),
        "{:?}",
        opened.aprons
    );
    let (mut south, mut north) = (198.0_f64, 201.0_f64);
    for apron in &opened.aprons {
        assert_eq!(apron.stretch, "deck");
        assert!((apron.length() - 3.0).abs() < 1e-6);
        assert!((ROAD - 0.1..ROAD).contains(&apron.first.2));
        south = south.min(apron.first.1).min(apron.second.1);
        north = north.max(apron.first.1).max(apron.second.1);
    }
    assert!(sag(&ground, south, north) <= 0.3 + 1e-6);
    let (ground, opened) = open(&track);
    assert!(opened.aprons.is_empty() && ground == filled());
}
