// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Heights under the wires: what each place asks for, the fixes of low spans and crossing lines.

#![expect(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers index slices of known length and fail loudly"
)]

use naves_core::flat::Rect;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::ObjectId;
use naves_core::power::LineClass;
use naves_core::power::clearance::{DeckSurface, Under, crossing_margin, fix_heights, margin};
use naves_core::power::lines::{PowerLine, power_lines};
use naves_core::power::models::{HV_TOWER, pole_model};
use naves_core::power::poles::{Arm, Pole, PoleGround, PowerNet, Span, place_poles};
use naves_core::power::wires::{WIRE_MAIN, net_wires, span_conductors, wire_height};
use naves_core::project::Project;
use naves_core::surround::{BuiltLine, KeepKind, KeptShape, LineKind, Outline, Surroundings};
use naves_formats::osm::{Node, OsmData, Way};

const WOOD5: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d";
const WOOD4_A: &str = "dz\\structures_bliss\\industrial\\power\\power_pole_wood4_a.p3d";

fn frame() -> MapGeo {
    MapGeo::new(&Project::new("P", 47.55, 12.975, 2000.0)).expect("a frame")
}

#[derive(Default, Clone)]
struct Scene(OsmData);

impl Scene {
    fn pole(&mut self, id: i64, x: f64, y: f64) {
        let (lat, lon) = frame().to_geo(x, y).expect("a place");
        let tags = [("power".to_string(), "pole".to_string())].into();
        self.0.nodes.insert(id, Node { id, lat, lon, tags });
    }

    fn minor(&mut self, id: i64, nodes: &[i64]) {
        self.way(id, "minor_line", nodes);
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

    fn lines(&self) -> Vec<PowerLine> {
        power_lines(&self.0, &frame())
    }

    fn reversed(&self) -> Scene {
        let mut out = self.clone();
        for way in out.0.ways.values_mut() {
            way.nodes.reverse();
        }
        out
    }
}

/// Mapped poles of one small line, as way 10, with ids from 1.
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

/// A ridge across the line at x = `at`: `high` above the ground at its middle, `flat_m` wide on top, then falling to
/// nothing within `side_m`.
fn ridge(x: f64, at: f64, high: f64, flat_m: f64, side_m: f64) -> f64 {
    let d = ((x - at).abs() - flat_m / 2.0).max(0.0);
    high * (1.0 - d / side_m).max(0.0)
}

fn ground<'a>(surroundings: &'a Surroundings, heightmap: &'a Heightmap) -> PoleGround<'a> {
    PoleGround {
        surroundings,
        heightmap,
        map_size_m: frame().map_size_m(),
        scale_h: 1.0,
    }
}

fn kept(kind: KeepKind, outline: Outline) -> KeptShape {
    KeptShape {
        kind,
        outline,
        trees_m: 9.0,
        bushes_m: 9.0,
        way: None,
        crown_air_m: None,
    }
}

fn ring(kind: KeepKind, x0: f64, y0: f64, x1: f64, y1: f64) -> KeptShape {
    let outer = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let holes = Vec::new();
    kept(kind, Outline::Ring { outer, holes })
}

fn strip(kind: KeepKind, points: &[(f64, f64)], half_m: f64) -> KeptShape {
    let line = points.to_vec();
    kept(kind, Outline::Strip { line, half_m })
}

fn shapes(kept: Vec<KeptShape>) -> Surroundings {
    Surroundings {
        lines: Vec::new(),
        kept,
    }
}

/// A road of 6 m that crosses the line at x.
fn crossing_road(x: f64) -> Surroundings {
    let course = vec![(x, 400.0), (x, 600.0)];
    Surroundings {
        lines: vec![BuiltLine {
            id: "r".into(),
            kind: LineKind::Road,
            original: course.clone(),
            built: vec![course.clone()],
            half_width_m: 3.0,
            unpaved: false,
            main: false,
        }],
        kept: vec![strip(KeepKind::Road, &course, 3.0)],
    }
}

/// A deck across the line from x0 to x1, and its footprint kept in the surroundings.
fn deck(x0: f64, x1: f64, height_m: f64) -> (DeckSurface, KeptShape) {
    let outline = vec![(x0, 480.0), (x1, 480.0), (x1, 520.0), (x0, 520.0)];
    let footprint = ring(KeepKind::Deck, x0, 480.0, x1, 520.0);
    (DeckSurface { outline, height_m }, footprint)
}

/// The roof of a building that stands, across the line from x0 to x1, with its top at `height_m`.
fn roof(x0: f64, x1: f64, height_m: f64) -> DeckSurface {
    DeckSurface {
        outline: vec![(x0, 480.0), (x1, 480.0), (x1, 520.0), (x0, 520.0)],
        height_m,
    }
}

/// A plain search over all roofs: the highest top of those over `at`, or within a metre of their edge, as
/// [`Under::need`] must find it with its grid.
fn plain_roof_top(roofs: &[DeckSurface], at: (f64, f64)) -> Option<f64> {
    let mut highest: Option<f64> = None;
    for roof in roofs {
        let [a, b, c, d] = [
            roof.outline[0],
            roof.outline[1],
            roof.outline[2],
            roof.outline[3],
        ];
        let rect = Rect {
            centre: (f64::midpoint(a.0, c.0), f64::midpoint(a.1, c.1)),
            along: (1.0, 0.0),
            half: ((b.0 - a.0) / 2.0, (d.1 - a.1) / 2.0),
        };
        if rect.distance(at) >= 0.5 {
            continue;
        }
        if !roof.height_m.is_finite() {
            return Some(f64::NAN);
        }
        highest = Some(highest.map_or(roof.height_m, |top: f64| top.max(roof.height_m)));
    }
    highest
}

fn margins(net: &PowerNet, under: &Under<'_>) -> Vec<f64> {
    (0..net.spans.len())
        .map(|i| margin(net, i, under).expect("a span"))
        .collect()
}

/// The net as placed, and as fixed.
fn fix(
    scene: &Scene,
    surroundings: &Surroundings,
    heightmap: &Heightmap,
    decks: &[DeckSurface],
) -> (PowerNet, PowerNet) {
    let ground = ground(surroundings, heightmap);
    let placed = place_poles(&scene.lines(), &ground);
    let under = Under::new(&ground, decks);
    let mut fixed = placed.clone();
    fix_heights(&mut fixed, &ground, &under);
    check(&fixed, &under);
    (placed, fixed)
}

/// Every wired span is high enough, none is longer than 126 m, the ids are unique.
fn check(net: &PowerNet, under: &Under<'_>) {
    let mut ids: Vec<String> = net.poles.iter().map(|p| p.id.to_string()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), net.poles.len(), "{net:#?}");
    for (i, span) in net.spans.iter().enumerate() {
        assert!(length(net, i) <= 126.0 + 1e-6, "{span:?}");
        if span.wired {
            let m = margin(net, i, under).expect("a span");
            assert!(m >= 0.0, "span {i} at {m}: {net:#?}");
        }
    }
}

fn length(net: &PowerNet, span: usize) -> f64 {
    let s = &net.spans[span];
    let (a, b) = (net.poles[s.from.0].at, net.poles[s.to.0].at);
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn pole<'a>(net: &'a PowerNet, id: &str) -> &'a Pole {
    net.poles
        .iter()
        .find(|p| p.id.to_string() == id)
        .unwrap_or_else(|| panic!("no pole {id} in {net:#?}"))
}

#[test]
fn a_roof_asks_for_a_metre_above_its_top() {
    let heightmap = flat();
    let surroundings = shapes(vec![
        strip(KeepKind::Road, &[(600.0, 400.0), (600.0, 600.0)], 3.0),
        strip(KeepKind::RailBed, &[(900.0, 400.0), (900.0, 600.0)], 1.5),
        ring(KeepKind::Lot, 1500.0, 480.0, 1520.0, 520.0),
    ]);
    let ground = ground(&surroundings, &heightmap);
    let roofs = [
        // over the ground, over a road, over a rail bed and over a lot
        roof(300.0, 320.0, 104.5),
        roof(600.0, 620.0, 106.0),
        roof(895.0, 925.0, 105.0),
        roof(1500.0, 1520.0, 100.0),
        // below the clearance of the ground: no surface of its own
        roof(400.0, 420.0, 100.5),
        roof(1600.0, 1620.0, 99.0),
    ];
    let under = Under::new(&ground, &[]).with_roofs(&roofs);
    for (x, surface, need, what) in [
        // 105.5 over 100 is more than the 105 that the ground asks
        (310.0, 104.5, 1.0, "a roof"),
        // a roof below what the ground asks is no surface: the ground is what is built
        (410.0, 100.0, 5.0, "the ground"),
        // over a road the roof asks for 1 m more than the road does
        (610.0, 106.0, 1.0, "a roof"),
        // over a rail bed the roof asks for less than the bed, which keeps its 7 m
        (900.0, 100.0, 7.0, "a rail bed"),
        // over a lot the roof asks for less than the lot, which keeps its 6 m
        (1510.0, 100.0, 6.0, "a lot"),
        (1610.0, 100.0, 5.0, "the ground"),
        // a road and the ground name themselves as they did
        (597.0, 100.0, 6.0, "a road"),
        (1550.0, 100.0, 5.0, "the ground"),
    ] {
        let (s, n) = under.need((x, 500.0));
        assert!(
            (s - surface).abs() < 1e-6 && (n - need).abs() < 1e-9,
            "x = {x}: {s} {n}"
        );
        assert_eq!(under.name((x, 500.0), n), what, "x = {x}");
    }
}

#[test]
fn a_wire_over_a_roof_is_ten_centimetres_low_or_fine() {
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let ground = ground(&surroundings, &heightmap);
    let placed = place_poles(&line(&[100.0, 190.0]).lines(), &ground);
    // the wire at its lowest, from a roof that is far above it
    let high = [roof(130.0, 160.0, 110.0)];
    let probe = Under::new(&ground, &[]).with_roofs(&high);
    let wire = margin(&placed, 0, &probe).expect("a span") + 111.0;
    assert!(wire > 106.0 && wire < 109.0, "the wire is at {wire}");
    for (below, wanted) in [(0.9, -0.1), (1.1, 0.1)] {
        let top = wire - below;
        let beside = [roof(130.0, 160.0, top)];
        let under = Under::new(&ground, &[]).with_roofs(&beside);
        let m = margin(&placed, 0, &under).expect("a span");
        assert!(
            (m - wanted).abs() < 0.02,
            "a wire {below} m over the roof at {top}: {m}"
        );
    }
}

#[test]
fn a_roof_of_no_height_is_no_surface_at_all() {
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let ground = ground(&surroundings, &heightmap);
    let nowhere = [roof(130.0, 160.0, f64::NAN)];
    let under = Under::new(&ground, &[]).with_roofs(&nowhere);
    let (surface, need) = under.need((140.0, 500.0));
    assert!(surface.is_nan(), "{surface}");
    assert!((need - 1.0).abs() < 1e-9, "{need}");
    assert_eq!(under.name((140.0, 500.0), need), "a roof");
    // no wire clears it
    let placed = place_poles(&line(&[100.0, 190.0]).lines(), &ground);
    assert!(
        margin(&placed, 0, &under).is_some_and(|m| m < 0.0),
        "{:?}",
        margin(&placed, 0, &under)
    );
}

#[test]
fn a_map_of_five_thousand_roofs_is_read_as_a_plain_search() {
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let ground = ground(&surroundings, &heightmap);
    // 5000 roofs of 10 m by 10 m on a grid of 28 m over the map
    let mut roofs = Vec::new();
    for i in 0..5000 {
        let x = 20.0 + f64::from(i % 71) * 28.0;
        let y = 20.0 + f64::from(i / 71) * 28.0;
        let top = 101.0 + f64::from(i % 17) * 0.25;
        roofs.push(DeckSurface {
            outline: vec![(x, y), (x + 10.0, y), (x + 10.0, y + 10.0), (x, y + 10.0)],
            height_m: top,
        });
    }
    let under = Under::new(&ground, &[]).with_roofs(&roofs);
    let mut next = 12345_u64;
    let mut at = || {
        next = next.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        #[expect(clippy::cast_precision_loss, reason = "a test place")]
        let x = (next >> 11) as f64 / (1_u64 << 53) as f64 * 2000.0;
        next = next.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        #[expect(clippy::cast_precision_loss, reason = "a test place")]
        let y = (next >> 11) as f64 / (1_u64 << 53) as f64 * 2000.0;
        (x, y)
    };
    // the same answer as a search over all of them
    for _ in 0..2000 {
        let p = at();
        let (surface, need) = under.need(p);
        let wanted = match plain_roof_top(&roofs, p) {
            // no roof there: the ground asks its 5 m
            None => (100.0, 5.0),
            // the ground asks more than the roof: 105 over 100 is more than 1 over the top
            Some(top) if top + 1.0 <= 105.0 => (100.0, 5.0),
            Some(top) => (top, 1.0),
        };
        assert!(
            (surface - wanted.0).abs() < 1e-6 && (need - wanted.1).abs() < 1e-9,
            "{p:?}: {surface} {need} of {wanted:?}",
        );
    }
    let points: Vec<(f64, f64)> = (0..200_000).map(|_| at()).collect();
    let started = std::time::Instant::now();
    let roofs_found = points.iter().filter(|&&p| under.need(p).1 < 5.0).count();
    let took = started.elapsed();
    assert!(roofs_found > 0, "no place is over a roof");
    let limit = if cfg!(debug_assertions) { 20.0 } else { 2.0 };
    assert!(
        took.as_secs_f64() < limit,
        "200 000 places took {took:?} with 5000 roofs"
    );
}

#[test]
fn flat_ground_needs_no_fix() {
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let (placed, fixed) = fix(&line(&[100.0, 190.0]), &surroundings, &heightmap, &[]);
    assert_eq!(placed, fixed);
    let ground = ground(&surroundings, &heightmap);
    let m = margin(&fixed, 0, &Under::new(&ground, &[])).expect("a span");
    assert!((m - 2.7).abs() < 0.05, "{m}");
    assert_eq!(margin(&fixed, 1, &Under::new(&ground, &[])), None);
}

#[test]
fn each_surface_asks_for_its_height() {
    let heightmap = flat();
    let (high, _) = deck(300.0, 320.0, 104.0);
    let (low, _) = deck(400.0, 420.0, 95.0);
    let decks = [high, low];
    let surroundings = shapes(vec![
        strip(KeepKind::Road, &[(100.0, 400.0), (100.0, 600.0)], 3.0),
        strip(KeepKind::Path, &[(150.0, 400.0), (150.0, 600.0)], 1.0),
        strip(KeepKind::Path, &[(200.0, 400.0), (200.0, 600.0)], 1.2),
        strip(KeepKind::RailBed, &[(250.0, 400.0), (250.0, 600.0)], 1.5),
        strip(KeepKind::RailBed, &[(310.0, 400.0), (310.0, 600.0)], 1.5),
        ring(KeepKind::Lot, 500.0, 480.0, 540.0, 520.0),
        ring(KeepKind::Building, 600.0, 480.0, 640.0, 520.0),
        ring(KeepKind::WaterBank, 700.0, 480.0, 740.0, 520.0),
    ]);
    let ground = ground(&surroundings, &heightmap);
    let under = Under::new(&ground, &decks);
    for (x, surface, need) in [
        (50.0, 100.0, 5.0),
        (100.0, 100.0, 6.0),
        (103.4, 100.0, 6.0),
        (103.6, 100.0, 5.0),
        (150.0, 100.0, 5.0),
        (200.0, 100.0, 6.0),
        (250.0, 100.0, 7.0),
        (252.1, 100.0, 5.0),
        (300.0, 104.0, 6.0),
        // a deck over a rail: the deck asks for the higher wire
        (310.0, 104.0, 6.0),
        (319.0, 104.0, 6.0),
        (320.4, 104.0, 6.0),
        (320.6, 100.0, 5.0),
        // a deck below the terrain: the terrain is what is built
        (410.0, 100.0, 6.0),
        (520.0, 100.0, 6.0),
        (620.0, 100.0, 5.0),
        (720.0, 100.0, 5.0),
    ] {
        let (s, n) = under.need((x, 500.0));
        assert!(
            (s - surface).abs() < 1e-6 && (n - need).abs() < 1e-9,
            "x = {x}: {s} {n}"
        );
    }
}

#[test]
fn a_crest_moves_or_adds_a_pole() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 140.0, 6.0, 0.0, 20.0));
    let (placed, fixed) = fix(
        &line(&[100.0, 180.0]),
        &Surroundings::default(),
        &heightmap,
        &[],
    );
    assert_eq!(
        (placed.poles.len(), fixed.poles.len()),
        (2, 3),
        "{fixed:#?}"
    );
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    let added = pole(&fixed, "power/way/10/raised/1/1");
    assert!(
        added.added && !added.moved && added.model == WOOD5,
        "{added:?}"
    );
    assert!((added.at.1 - 500.0).abs() < 1e-6, "{added:?}");
    assert!(added.foot_m > 103.0, "{added:?}");
    // the spans stay in the order of the line, joined by the new pole
    assert_eq!(fixed.spans.len(), 2);
    assert_eq!(fixed.spans[0].to.0, 2);
    assert_eq!(fixed.spans[1].from.0, 2);
    assert_eq!(fixed.spans[1].to.0, placed.spans[0].to.0);
}

#[test]
fn a_pole_moves_to_higher_ground_before_one_is_added() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 185.0, 5.0, 6.0, 15.0));
    let (placed, fixed) = fix(
        &line(&[100.0, 160.0, 220.0]),
        &Surroundings::default(),
        &heightmap,
        &[],
    );
    assert_eq!(fixed.poles.len(), placed.poles.len(), "{fixed:#?}");
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    let p = pole(&fixed, "power/node/2/0");
    assert!(p.moved && p.at.0 > 160.0 && p.at.0 <= 180.0 + 1e-6, "{p:?}");
    assert!((p.at.0 - 160.0).fract() < 1e-6, "{p:?}");
    let want = heightmap.sample_game(p.at.0 - 0.2, 500.0);
    assert!((p.foot_m - want).abs() < 0.05, "{p:?} {want}");
}

#[test]
fn an_embankment_gets_its_6_m() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 140.0, 3.0, 12.0, 8.0));
    let surroundings = crossing_road(140.0);
    let (placed, fixed) = fix(&line(&[100.0, 180.0]), &surroundings, &heightmap, &[]);
    let ground = ground(&surroundings, &heightmap);
    let under = Under::new(&ground, &[]);
    assert!(margins(&placed, &under)[0] < -0.9);
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    assert_eq!(fixed.poles.len(), 3, "{fixed:#?}");
}

#[test]
fn a_fix_never_puts_a_pole_on_a_road() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 140.0, 6.0, 0.0, 20.0));
    let (_, fixed) = fix(
        &line(&[100.0, 180.0]),
        &crossing_road(140.0),
        &heightmap,
        &[],
    );
    assert_eq!(fixed.poles.len(), 3, "{fixed:#?}");
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    for p in &fixed.poles {
        assert!((p.at.0 - 140.0).abs() >= 3.0 + 1.0 + 0.2 - 1e-6, "{p:?}");
    }
}

#[test]
fn rail_needs_7_m() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 140.0, 1.2, 12.0, 8.0));
    let rail = shapes(vec![strip(
        KeepKind::RailBed,
        &[(140.0, 400.0), (140.0, 600.0)],
        1.5,
    )]);
    let scene = line(&[100.0, 180.0]);
    // without the rail the span has room to spare
    let (placed, fixed) = fix(&scene, &Surroundings::default(), &heightmap, &[]);
    assert_eq!(placed, fixed);
    let (placed, fixed) = fix(&scene, &rail, &heightmap, &[]);
    let ground = ground(&rail, &heightmap);
    assert!(margins(&placed, &Under::new(&ground, &[]))[0] < 0.0);
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    assert_ne!(placed, fixed);
}

#[test]
fn a_deck_counts_from_its_top_and_the_taller_poles_clear_it() {
    let heightmap = flat();
    let (deck, footprint) = deck(182.0, 198.0, 102.7);
    let decks = [deck];
    let surroundings = shapes(vec![footprint]);
    let scene = line(&[100.0, 160.0, 220.0, 280.0]);
    let (placed, fixed) = fix(&scene, &surroundings, &heightmap, &decks);
    let ground = ground(&surroundings, &heightmap);
    let under = Under::new(&ground, &decks);
    assert!(margins(&placed, &under)[1] < 0.0);
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    assert_eq!(fixed.poles.len(), 4, "{fixed:#?}");
    let models: Vec<&str> = fixed.poles.iter().map(|p| p.model.as_str()).collect();
    assert_eq!(models[1..3], [WOOD4_A, WOOD4_A], "{fixed:#?}");
    assert!(fixed.poles.iter().all(|p| !p.moved), "{fixed:#?}");
}

#[test]
fn a_run_of_low_spans_is_fixed_one_after_the_other() {
    // two decks that leave no room to move or add a pole
    let heightmap = flat();
    let (one, first) = deck(162.0, 218.0, 103.3);
    let (two, second) = deck(222.0, 278.0, 103.3);
    let decks = [one, two];
    let surroundings = shapes(vec![first, second]);
    let scene = line(&[100.0, 160.0, 220.0, 280.0, 340.0]);
    let (placed, fixed) = fix(&scene, &surroundings, &heightmap, &decks);
    let ground = ground(&surroundings, &heightmap);
    let before = margins(&placed, &Under::new(&ground, &decks));
    assert!(before[1] < 0.0 && before[2] < 0.0, "{before:?}");
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    let models: Vec<&str> = fixed.poles.iter().map(|p| p.model.as_str()).collect();
    assert_eq!(models[1..4], [WOOD4_A, WOOD4_A, WOOD4_A], "{fixed:#?}");
}

#[test]
fn an_end_pole_is_not_made_taller() {
    let heightmap = flat();
    let (deck, footprint) = deck(122.0, 138.0, 102.7);
    let surroundings = shapes(vec![footprint]);
    let scene = line(&[100.0, 160.0, 220.0]);
    let (placed, fixed) = fix(&scene, &surroundings, &heightmap, &[deck]);
    assert_eq!(placed.poles, fixed.poles);
    assert!(!fixed.spans[0].wired && fixed.spans[1].wired, "{fixed:#?}");
}

#[test]
fn a_hopeless_span_has_no_wires() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 140.0, 30.0, 4.0, 8.0));
    let water = shapes(vec![ring(KeepKind::WaterBank, 101.0, 450.0, 179.0, 550.0)]);
    let (placed, fixed) = fix(&line(&[100.0, 180.0]), &water, &heightmap, &[]);
    assert_eq!(placed.poles, fixed.poles);
    assert_eq!(fixed.spans.len(), 1);
    assert!(!fixed.spans[0].wired, "{fixed:#?}");
}

#[test]
fn terrain_that_is_no_number_leaves_no_wires() {
    let heightmap = terrain(|x, _| {
        if (130.0..150.0).contains(&x) {
            f64::NAN
        } else {
            100.0
        }
    });
    let (_, fixed) = fix(
        &line(&[100.0, 180.0]),
        &Surroundings::default(),
        &heightmap,
        &[],
    );
    assert!(!fixed.spans[0].wired, "{fixed:#?}");
}

#[test]
fn a_move_that_spoils_the_next_span_is_not_taken() {
    let heightmap = flat();
    let (next, first) = deck(128.0, 132.0, 102.18);
    let (failing, second) = deck(188.0, 192.0, 102.28);
    let decks = [next, failing];
    let surroundings = shapes(vec![first, second]);
    let scene = line(&[100.0, 160.0, 220.0, 280.0]);
    let (placed, fixed) = fix(&scene, &surroundings, &heightmap, &decks);
    let ground = ground(&surroundings, &heightmap);
    let before = margins(&placed, &Under::new(&ground, &decks));
    assert!(
        (0.0..0.1).contains(&before[0]) && (-0.1..0.0).contains(&before[1]),
        "{before:?}"
    );
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    // moving the second pole would lengthen the first span over its deck
    assert!(!pole(&fixed, "power/node/2/0").moved, "{fixed:#?}");
    assert!(pole(&fixed, "power/node/3/0").moved, "{fixed:#?}");
}

#[test]
fn a_span_on_a_steep_slope_keeps_its_height() {
    let slope = 30.0_f64.to_radians().tan();
    // a slope with a step up in the middle of the span
    let heightmap = terrain(|x, _| x * slope + ridge(x, 190.0, 4.0, 8.0, 10.0));
    let (placed, fixed) = fix(
        &line(&[100.0, 160.0, 220.0, 280.0]),
        &Surroundings::default(),
        &heightmap,
        &[],
    );
    let surroundings = Surroundings::default();
    let ground = ground(&surroundings, &heightmap);
    assert!(margins(&placed, &Under::new(&ground, &[]))[1] < 0.0);
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
}

fn crossing() -> Scene {
    let mut s = line(&[100.0, 180.0]);
    s.pole(11, 140.0, 470.0);
    s.pole(12, 140.0, 530.0);
    s.minor(20, &[11, 12]);
    s
}

#[test]
fn crossing_lines_keep_1_m() {
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let (placed, fixed) = fix(&crossing(), &surroundings, &heightmap, &[]);
    let m = crossing_margin(&placed, 0, 1).expect("they cross");
    assert!((-0.75..-0.6).contains(&m), "{m}");
    assert_eq!(crossing_margin(&placed, 1, 0), Some(m));
    assert_eq!(crossing_margin(&placed, 0, 0), None);
    assert_eq!(crossing_margin(&placed, 0, 2), None);
    let wired: Vec<(i64, bool)> = fixed.spans.iter().map(|s| (s.way, s.wired)).collect();
    assert_eq!(wired, [(10, true), (20, false)]);
    assert_eq!(fixed.poles, placed.poles);
}

#[test]
fn spans_high_above_each_other_may_cross_and_neighbours_do_not_cross() {
    // the second line stands 3 m higher than the first where they cross
    let heightmap = terrain(|_, y| 100.0 + if (y - 500.0).abs() > 20.0 { 3.0 } else { 0.0 });
    let surroundings = Surroundings::default();
    let (placed, fixed) = fix(&crossing(), &surroundings, &heightmap, &[]);
    let m = crossing_margin(&placed, 0, 1).expect("they cross");
    assert!(m > 1.0, "{m}");
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    let straight = place_poles(
        &line(&[100.0, 160.0, 220.0]).lines(),
        &ground(&surroundings, &heightmap),
    );
    assert_eq!(crossing_margin(&straight, 0, 1), None);
}

#[test]
fn of_two_crossing_spans_of_one_length_the_later_one_loses() {
    let mut s = line(&[100.0, 180.0]);
    s.pole(11, 140.0, 460.0);
    s.pole(12, 140.0, 540.0);
    s.minor(20, &[11, 12]);
    let heightmap = flat();
    let (_, fixed) = fix(&s, &Surroundings::default(), &heightmap, &[]);
    let wired: Vec<(i64, bool)> = fixed.spans.iter().map(|s| (s.way, s.wired)).collect();
    assert_eq!(wired, [(10, true), (20, false)]);
}

/// Whether the conductors keep their order: at both ends each is left of the next, seen from the span's start.
fn in_order(net: &PowerNet, span: usize) {
    let s = &net.spans[span];
    let (a, b) = (net.poles[s.from.0].at, net.poles[s.to.0].at);
    let left = (a.1 - b.1, b.0 - a.0);
    let wires = span_conductors(net, span).expect("conductors");
    for end in 0..2 {
        let across: Vec<f64> = wires
            .iter()
            .map(|w| w[end][0] * left.0 + w[end][2] * left.1)
            .collect();
        assert!(
            across[0] > across[1] && across[1] > across[2],
            "span {span} end {end}: {across:?}"
        );
    }
    let mut points: Vec<[u64; 3]> = wires
        .iter()
        .flatten()
        .map(|p| p.map(f64::to_bits))
        .collect();
    points.sort_unstable();
    points.dedup();
    assert_eq!(points.len(), 6);
}

#[test]
fn conductors_keep_their_order_from_pole_to_pole() {
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let ground = ground(&surroundings, &heightmap);
    let mut net = place_poles(&line(&[100.0, 160.0, 220.0]).lines(), &ground);
    for i in 0..net.spans.len() {
        in_order(&net, i);
    }
    // the middle pole faces the other way
    net.poles[1].yaw += std::f64::consts::PI;
    for i in 0..net.spans.len() {
        in_order(&net, i);
    }
    let first = span_conductors(&net, 0).expect("conductors");
    let own = net.poles[1]
        .conductors(Arm::Main, net.poles[0].at)
        .expect("a model");
    // it faces back: its +x end is now left of the line
    assert_eq!([first[0][1], first[2][1]], [own[2], own[0]]);
    assert_eq!(span_conductors(&net, 9), None);
    net.poles[1].model = "other.p3d".into();
    assert_eq!(span_conductors(&net, 0), None);
    assert_eq!(margin(&net, 0, &Under::new(&ground, &[])), None);
}

#[test]
fn the_arms_of_a_joint_keep_their_order() {
    let mut s = Scene::default();
    s.pole(9, 200.0, 200.0);
    s.pole(1, 160.0, 200.0);
    s.pole(2, 240.0, 200.0);
    s.pole(3, 200.0, 240.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    let heightmap = flat();
    let surroundings = Surroundings::default();
    let net = place_poles(&s.lines(), &ground(&surroundings, &heightmap));
    assert!(
        net.spans
            .iter()
            .any(|s| s.from.1 == Arm::LowerPlus || s.to.1 == Arm::LowerPlus)
    );
    for i in 0..net.spans.len() {
        in_order(&net, i);
    }
}

#[test]
fn a_joint_and_a_map_edge_pole_do_not_move() {
    let mut s = Scene::default();
    s.pole(9, 200.0, 200.0);
    s.pole(1, 140.0, 200.0);
    s.pole(2, 260.0, 200.0);
    s.pole(3, 200.0, 260.0);
    s.minor(10, &[1, 9]);
    s.minor(20, &[9, 2]);
    s.minor(30, &[3, 9]);
    s.pole(20, 40.0, 700.0);
    s.pole(21, -40.0, 700.0);
    s.minor(40, &[20, 21]);
    let heightmap = terrain(|x, y| {
        100.0
            + ridge(x, 230.0, 5.0, 4.0, 8.0)
            + if y > 600.0 {
                ridge(x, 20.0, 5.0, 4.0, 8.0)
            } else {
                0.0
            }
    });
    let (placed, fixed) = fix(&s, &Surroundings::default(), &heightmap, &[]);
    for p in &placed.poles {
        let now = pole(&fixed, &p.id.to_string());
        assert!(!now.moved && now.at == p.at, "{now:?}");
    }
    assert_eq!(
        pole(&fixed, "power/node/9/0").model,
        pole(&placed, "power/node/9/0").model
    );
}

/// A line from west to east through node 9 at (200, 200), with through poles on both sides, and lines from the
/// north and south.
fn four_at_a_joint() -> Scene {
    let mut s = Scene::default();
    for (id, x, y) in [
        (1, 80.0, 200.0),
        (2, 140.0, 200.0),
        (9, 200.0, 200.0),
        (3, 260.0, 200.0),
        (4, 320.0, 200.0),
        (5, 200.0, 260.0),
        (6, 200.0, 140.0),
    ] {
        s.pole(id, x, y);
    }
    s.minor(10, &[1, 2, 9]);
    s.minor(20, &[9, 3, 4]);
    s.minor(30, &[5, 9]);
    s.minor(40, &[6, 9]);
    s
}

/// The joint pole and the end poles beside it are where they were, and of the same model.
fn joint_stays(placed: &PowerNet, fixed: &PowerNet) {
    let near = |p: &&Pole| (p.at.0 - 200.0).hypot(p.at.1 - 200.0) < 7.0;
    let before: Vec<&Pole> = placed.poles.iter().filter(near).collect();
    assert_eq!(before.len(), 3, "{placed:#?}");
    for p in before {
        let now = pole(fixed, &p.id.to_string());
        assert!(now.at == p.at && now.model == p.model, "{p:?} {now:?}");
    }
}

#[test]
fn the_shared_pole_of_four_lines_does_not_move() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 225.0, 5.0, 4.0, 8.0));
    let (placed, fixed) = fix(
        &four_at_a_joint(),
        &Surroundings::default(),
        &heightmap,
        &[],
    );
    assert!(pole(&placed, "power/node/9/0").joint);
    assert!(!pole(&placed, "power/node/2/0").joint);
    joint_stays(&placed, &fixed);
}

#[test]
fn the_shared_pole_of_four_lines_is_not_made_taller() {
    let heightmap = flat();
    let outline = vec![
        (162.0, 180.0),
        (198.0, 180.0),
        (198.0, 220.0),
        (162.0, 220.0),
    ];
    let surroundings = shapes(vec![ring(KeepKind::Deck, 162.0, 180.0, 198.0, 220.0)]);
    let deck = DeckSurface {
        outline,
        height_m: 102.7,
    };
    let (placed, fixed) = fix(&four_at_a_joint(), &surroundings, &heightmap, &[deck]);
    joint_stays(&placed, &fixed);
    assert!(fixed.spans.iter().any(|s| !s.wired), "{fixed:#?}");
}

#[test]
fn an_end_pole_beside_a_tower_stays() {
    let mut s = line(&[140.0, 200.0, 260.0]);
    s.pole(7, 260.0, 430.0);
    s.pole(8, 260.0, 570.0);
    s.way(50, "line", &[7, 3, 8]);
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 225.0, 5.0, 4.0, 8.0));
    let (placed, fixed) = fix(&s, &Surroundings::default(), &heightmap, &[]);
    let end = placed
        .poles
        .iter()
        .find(|p| (p.at.0 - 254.0).abs() < 0.1)
        .expect("an end pole 6 m from the tower");
    let now = pole(&fixed, &end.id.to_string());
    assert!(now.at == end.at && now.model == end.model, "{now:?}");
}

#[test]
fn a_move_is_limited_by_the_shorter_of_the_spans() {
    // higher ground 12 to 20 m behind the second pole, which has only 30 m behind it
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 111.0, 4.0, 8.0, 3.0));
    let (deck, footprint) = deck(148.0, 152.0, 102.7);
    // no pole may stand ahead of it
    let water = ring(KeepKind::WaterBank, 131.0, 450.0, 199.0, 550.0);
    let surroundings = shapes(vec![footprint, water]);
    let scene = line(&[100.0, 130.0, 200.0]);
    let (_, fixed) = fix(&scene, &surroundings, &heightmap, &[deck]);
    let p = pole(&fixed, "power/node/2/0");
    assert!(p.at.0 >= 120.0 - 1e-6, "{fixed:#?}");
}

#[test]
fn a_move_may_leave_a_span_over_90_m_where_nothing_else_helps() {
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 200.0, 4.0, 8.0, 4.0));
    let (under_the_pole, _) = deck(186.0, 190.0, 103.5);
    // no other pole may stand on the first span
    let water = shapes(vec![ring(KeepKind::WaterBank, 101.0, 450.0, 187.0, 550.0)]);
    let scene = line(&[100.0, 188.0, 276.0]);
    let (placed, fixed) = fix(&scene, &water, &heightmap, &[under_the_pole]);
    assert_eq!(fixed.poles.len(), placed.poles.len(), "{fixed:#?}");
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    let long = length(&fixed, 0);
    assert!(long > 90.0 && long <= 126.0, "{long}: {fixed:#?}");
}

#[test]
fn a_pole_added_after_an_added_one_is_numbered_after_it() {
    // 200 m in three pieces, with a crest in the middle one
    let heightmap = terrain(|x, _| 100.0 + ridge(x, 200.0, 6.0, 0.0, 8.0));
    let (placed, fixed) = fix(
        &line(&[100.0, 300.0]),
        &Surroundings::default(),
        &heightmap,
        &[],
    );
    assert_eq!(placed.poles[1].id.to_string(), "power/way/10/after/1/1");
    assert_eq!(fixed.poles.len(), placed.poles.len() + 1, "{fixed:#?}");
    assert!(pole(&fixed, "power/way/10/raised/1/2").added);
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
}

#[test]
fn a_ring_is_fixed_like_any_line() {
    let mut s = Scene::default();
    for (id, x, y) in [
        (1, 100.0, 500.0),
        (2, 160.0, 500.0),
        (3, 160.0, 560.0),
        (4, 100.0, 560.0),
    ] {
        s.pole(id, x, y);
    }
    s.minor(10, &[1, 2, 3, 4, 1]);
    // a crest under the side that closes the ring
    let heightmap =
        terrain(|x, y| 100.0 + 6.0 * (1.0 - (x - 100.0).hypot(y - 530.0) / 12.0).max(0.0));
    let (placed, fixed) = fix(&s, &Surroundings::default(), &heightmap, &[]);
    assert_eq!(placed.spans.len(), 4);
    assert!(fixed.spans.iter().all(|s| s.wired), "{fixed:#?}");
    assert_ne!(placed, fixed);
    // still one ring: each pole has two spans
    for n in 0..fixed.poles.len() {
        let spans = fixed
            .spans
            .iter()
            .filter(|s| s.from.0 == n || s.to.0 == n)
            .count();
        assert_eq!(spans, 2, "{fixed:#?}");
    }
}

#[test]
fn a_span_that_loses_its_wires_takes_none() {
    // 40 m across 60 m across 80 m: the middle one gives way to the long one, the short one to nothing
    let mut s = line(&[100.0, 180.0]);
    s.pole(11, 140.0, 480.0);
    s.pole(12, 140.0, 540.0);
    s.minor(20, &[11, 12]);
    s.pole(21, 120.0, 525.0);
    s.pole(22, 160.0, 525.0);
    s.minor(30, &[21, 22]);
    let heightmap = flat();
    let (_, fixed) = fix(&s, &Surroundings::default(), &heightmap, &[]);
    let mut wired: Vec<(i64, bool)> = fixed.spans.iter().map(|s| (s.way, s.wired)).collect();
    wired.sort_unstable();
    assert_eq!(wired, [(10, true), (20, false), (30, true)], "{fixed:#?}");
}

#[test]
fn a_deck_of_no_height_fails_the_span() {
    let heightmap = flat();
    for height_m in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let (broken, _) = deck(130.0, 150.0, height_m);
        let (_, fixed) = fix(
            &line(&[100.0, 180.0]),
            &Surroundings::default(),
            &heightmap,
            &[broken],
        );
        assert!(!fixed.spans[0].wired, "{height_m}: {fixed:#?}");
    }
}

/// Lines over rolling ground with a road, a rail and a joint.
fn hills() -> (Scene, Surroundings, Heightmap) {
    let mut s = line(&[100.0, 170.0, 240.0, 320.0, 390.0]);
    s.pole(11, 240.0, 570.0);
    s.minor(20, &[11, 3]);
    s.pole(21, 150.0, 440.0);
    s.pole(22, 210.0, 560.0);
    s.minor(30, &[21, 22]);
    let mut surroundings = crossing_road(205.0);
    surroundings.kept.push(strip(
        KeepKind::RailBed,
        &[(355.0, 400.0), (355.0, 600.0)],
        1.5,
    ));
    let heightmap = terrain(|x, y| 100.0 + 4.0 * (x / 17.0).sin() + 2.0 * (y / 23.0).cos());
    (s, surroundings, heightmap)
}

#[test]
fn reversed_ways_give_the_same_net() {
    let (scene, surroundings, heightmap) = hills();
    let (placed, fixed) = fix(&scene, &surroundings, &heightmap, &[]);
    assert_ne!(placed, fixed);
    let (_, again) = fix(&scene.reversed(), &surroundings, &heightmap, &[]);
    assert_eq!(fixed, again);
}

// --- towers (design 5.2, 5.4) ---------------------------------------------------------------------------------

/// A tower at (`x`, `y`) whose x axis heads `heading` radians clockwise from north, with its foot on flat ground.
fn tower(x: f64, y: f64, heading: f64) -> Pole {
    Pole {
        id: ObjectId {
            feature: format!("node/{x}"),
            preset: "power".into(),
            slot: 0,
        },
        at: (x, y),
        yaw: heading - std::f64::consts::FRAC_PI_2,
        model: HV_TOWER.path.into(),
        class: LineClass::High,
        foot_m: 100.0,
        added: false,
        moved: false,
        joint: false,
    }
}

/// Towers 300 m apart on an east-west line, each turned off the line by its angle in degrees.
fn towers(first: f64, second: f64) -> PowerNet {
    let heading = |off: f64| std::f64::consts::FRAC_PI_2 + off.to_radians();
    PowerNet {
        poles: vec![
            tower(100.0, 500.0, heading(first)),
            tower(400.0, 500.0, heading(second)),
        ],
        spans: vec![Span {
            from: (0, Arm::Main),
            to: (1, Arm::Main),
            class: LineClass::High,
            way: 1,
            wired: true,
        }],
        ..PowerNet::default()
    }
}

const TURNS: [f64; 6] = [0.0, 180.0, 40.0, -40.0, 140.0, -160.0];

/// The point of a tower's model (x, up, z) that `point` in the world is.
fn in_model(pole: &Pole, point: [f64; 3]) -> [f64; 3] {
    let (sin, cos) = pole.yaw.sin_cos();
    let (east, north) = (point[0] - pole.at.0, point[2] - pole.at.1);
    [
        east * cos - north * sin,
        point[1] - pole.foot_m - HV_TOWER.half_height_m,
        east * sin + north * cos,
    ]
}

#[test]
fn a_tower_has_six_conductors_and_an_earth_wire_at_its_insulators() {
    assert_eq!(pole_model(HV_TOWER.path), Some(&HV_TOWER));
    assert_eq!((HV_TOWER.half_height_m, HV_TOWER.half_base_m), (9.32, 1.0));
    assert_eq!(HV_TOWER.half_box_m, [0.845, 9.32, 2.761]);
    let arms = [
        (2.95, 2.16),
        (4.86, 2.51),
        (6.61, 2.01),
        (2.95, -2.12),
        (4.86, -2.52),
        (6.61, -1.98),
        (9.30, 0.0),
    ];
    let pole = tower(100.0, 500.0, std::f64::consts::FRAC_PI_2);
    // to the next tower (east, +x) and to the previous one (west, -x)
    for (toward, x) in [((400.0, 500.0), 0.73), ((-200.0, 500.0), -0.70)] {
        let points = pole.conductors(Arm::Main, toward).expect("a tower");
        assert_eq!(points.len(), arms.len());
        for (point, (up, z)) in points.into_iter().zip(arms) {
            let want = [if z == 0.0 { 0.013 } else { x }, up, z];
            let got = in_model(&pole, point);
            assert!(
                (0..3).all(|i| (got[i] - want[i]).abs() < 1e-9),
                "{got:?} {want:?}"
            );
        }
    }
    assert_eq!(pole.conductors(Arm::LowerPlus, (400.0, 500.0)), None);
}

#[test]
fn tower_conductors_do_not_cross() {
    for first in TURNS {
        for second in TURNS {
            let net = towers(first, second);
            let wires = span_conductors(&net, 0).expect("conductors");
            assert_eq!(wires.len(), 7);
            // the ends of each wire are on the same height of both towers, on the side the other tower is
            for (i, wire) in wires.iter().enumerate() {
                let in_models = [
                    in_model(&net.poles[0], wire[0]),
                    in_model(&net.poles[1], wire[1]),
                ];
                assert!(
                    (in_models[0][1] - in_models[1][1]).abs() < 0.11,
                    "{first} {second} wire {i}: {in_models:?}"
                );
                for (end, (pole, to)) in in_models.iter().zip([(0, 400.0), (1, 100.0)]) {
                    // the model's x axis is east by cos(yaw)
                    let ahead = net.poles[pole].yaw.cos() * (to - net.poles[pole].at.0) > 0.0;
                    let x = match (end[2].abs() < 1e-9, ahead) {
                        (true, _) => 0.013,
                        (false, true) => 0.73,
                        (false, false) => -0.70,
                    };
                    assert!(
                        (end[0] - x).abs() < 1e-9,
                        "{first} {second} wire {i}: {end:?}"
                    );
                }
            }
            // left stays left (north of this east-west line), and no two wires of one height cross on the map
            for level in wires.chunks(2).take(3) {
                let [left, right] = [level[0], level[1]];
                for end in 0..2 {
                    assert!(
                        left[end][2] > 500.0 && right[end][2] < 500.0,
                        "{first} {second}: {left:?} {right:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_earth_wire_is_on_top() {
    for first in TURNS {
        for second in TURNS {
            let wires = span_conductors(&towers(first, second), 0).expect("conductors");
            let (earth, others) = wires.split_last().expect("wires");
            for wire in others {
                for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let height = |w: &[[f64; 3]; 2]| wire_height(w[0], w[1], LineClass::High, t);
                    assert!(height(earth) > height(wire) + 2.0, "{first} {second}");
                }
            }
        }
    }
}

#[test]
fn a_300_m_span_on_flat_ground_clears_6_m() {
    let net = towers(0.0, 0.0);
    let lowest = span_conductors(&net, 0)
        .expect("conductors")
        .iter()
        .flat_map(|w| {
            (0..=3000).map(|i| wire_height(w[0], w[1], LineClass::High, f64::from(i) / 3000.0))
        })
        .fold(f64::INFINITY, f64::min)
        - 100.0;
    // the lower arms hang at 12.27 m; from insulator to insulator the span is 298.6 m and sags 4.48 m
    assert!(lowest > 6.0 && (lowest - 7.79).abs() < 0.02, "{lowest}");
}

#[test]
fn one_middle_arm_of_a_tower_is_on_the_map() {
    let net = towers(0.0, 0.0);
    let pieces = net_wires(&net);
    assert_eq!(pieces.len(), 21);
    let on_map: Vec<usize> = (0..pieces.len())
        .filter(|&i| pieces[i].model == WIRE_MAIN)
        .collect();
    assert_eq!(on_map.len(), 3, "the three pieces of one conductor");
    let conductor = on_map[0] / 3;
    assert_eq!(
        on_map,
        [3 * conductor, 3 * conductor + 1, 3 * conductor + 2]
    );
    let wires = span_conductors(&net, 0).expect("conductors");
    let up = wires[conductor][0][1] - 100.0 - HV_TOWER.half_height_m;
    assert!((up - 4.86).abs() < 1e-9, "a middle arm: {up}");
}

#[test]
fn a_tower_and_a_pole_have_no_wires_between_them() {
    let mut net = towers(0.0, 0.0);
    net.poles[1].model = WOOD5.into();
    assert_eq!(span_conductors(&net, 0), None);
    assert_eq!(net_wires(&net), []);
}
