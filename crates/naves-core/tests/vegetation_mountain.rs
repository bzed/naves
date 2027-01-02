// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mountain pine of an alpine map stands where scrub is drawn, and no tree on drawn rock near the tree line
//! (mountain forest design 2).

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "test code and helpers; failing loudly is the point, the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::GeneratedObject;
use naves_core::project::{BandSetting, Project, TreeCoverFile};
use naves_core::surface::SurfaceClass;
use naves_core::treecover::TreeCover;
use naves_core::vegetation::fills::{place_fills, vegetation_fills};
use naves_core::vegetation::measured::MeasuredCover;
use naves_core::vegetation::tags::Kind;
use naves_core::vegetation::tree_line::TreeLineFrom;
use naves_formats::osm::{Node, OsmData, Way};

#[path = "common/veg.rs"]
mod veg;

use veg::{Veg, project};

/// Land cover codes.
const TREES: u8 = 10;
const SHRUBS: u8 = 20;
const GRASS: u8 = 30;
const BARE: u8 = 60;

/// A map whose ground has the real height `height(x, y)`.
fn ground(height: impl Fn(f64, f64) -> f64) -> Heightmap {
    let cell = 1000.0 / 256.0;
    Heightmap {
        size: 256,
        cell_m: cell as f32,
        h: (0..256 * 256)
            .map(|i| height(f64::from(i % 256) * cell, f64::from(i / 256) * cell) as f32)
            .collect(),
    }
}

/// Ground that rises by 0.6 to the north from `south_m`.
fn rising(south_m: f64) -> Heightmap {
    ground(move |_, y| south_m + 0.6 * y)
}

/// A closed way around the rectangle from `low` to `high` with a tag.
fn area(osm: &mut OsmData, low: (f64, f64), high: (f64, f64), (key, value): (&str, &str)) {
    let frame = MapGeo::new(&project()).unwrap();
    let way = i64::try_from(osm.ways.len()).unwrap() + 1;
    let corners = [low, (high.0, low.1), high, (low.0, high.1)];
    let mut nodes = Vec::new();
    for (i, (x, y)) in (0..).zip(corners) {
        let id = way * 10 + i;
        put_node(osm, &frame, id, (x, y), &[]);
        nodes.push(id);
    }
    nodes.push(way * 10);
    let tags = [(key.to_owned(), value.to_owned())].into();
    osm.ways.insert(
        way,
        Way {
            id: way,
            nodes,
            tags,
        },
    );
}

fn put_node(osm: &mut OsmData, frame: &MapGeo, id: i64, at: (f64, f64), tags: &[(&str, &str)]) {
    let (lat, lon) = frame.to_geo(at.0, at.1).unwrap();
    let tags = tags
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    osm.nodes.insert(id, Node { id, lat, lon, tags });
}

fn all(v: &Veg) -> Vec<GeneratedObject> {
    v.run(0.0, 0.0, 999.0, 999.0)
}

fn is_pine(o: &GeneratedObject) -> bool {
    o.model.contains("pinusmugo")
}

/// The share of the box from `low` to `high` that lies within 2 m of a mountain pine of `plants`.
fn pine_ground(plants: &[GeneratedObject], low: (f64, f64), high: (f64, f64)) -> f64 {
    ground_near_pines(plants, low, high, 2.0)
}

/// The share of the box from `low` to `high` that lies within `reach` metres of a mountain pine of `plants`.
fn ground_near_pines(
    plants: &[GeneratedObject],
    low: (f64, f64),
    high: (f64, f64),
    reach: f64,
) -> f64 {
    let pines: Vec<_> = plants.iter().filter(|o| is_pine(o)).collect();
    let (mut inside, mut all) = (0_u32, 0_u32);
    let mut y = low.1 + 1.0;
    while y < high.1 {
        let mut x = low.0 + 1.0;
        while x < high.0 {
            all += 1;
            inside += u32::from(pines.iter().any(|o| (o.x - x).hypot(o.y - y) <= reach));
            x += 4.0;
        }
        y += 4.0;
    }
    f64::from(inside) / f64::from(all)
}

fn mapped(x: f64) -> bool {
    (200.0..600.0).contains(&x)
}

#[test]
fn drawn_scrub_is_a_closed_thicket_from_500_m_below_the_line() {
    // 1100 to 1700 m, the tree line at 1900 m: the pine begins at 1400 to 1500 m, a place counts up to 140 m higher
    // or lower
    let v = Veg::on_mountain(
        project(),
        &|x, _| if mapped(x) { SHRUBS } else { GRASS },
        OsmData::default(),
        rising(1100.0),
        (1900.0, TreeLineFrom::DrawnWood),
    );
    let plants = all(&v);
    let scrub = |o: &&GeneratedObject| o.id.feature.starts_with("scrub:");
    let high: Vec<_> = plants.iter().filter(|o| o.y > 910.0).collect();
    assert!(high.iter().all(|o| is_pine(o) && mapped_near(o.x)));
    assert!(!high.iter().any(scrub));
    let share = |reach| ground_near_pines(&plants, (210.0, 910.0), (590.0, 990.0), reach);
    let (closed, crowns) = (share(3.0), share(2.0));
    assert!(closed > 0.85, "{closed}");
    // with narrow gaps, which the crowns leave open
    assert!((0.65..0.90).contains(&crowns), "{crowns}");
    // ordinary scrub far below
    let low: Vec<_> = plants.iter().filter(|o| o.y < 250.0).collect();
    assert!(low.iter().filter(|o| scrub(o)).count() > 50);
    assert!(!low.iter().any(|o| is_pine(o)));
    // both where they mix
    let middle = |f: &dyn Fn(&GeneratedObject) -> bool| {
        plants
            .iter()
            .filter(|o| (350.0..850.0).contains(&o.y) && f(o))
            .count()
    };
    assert!(middle(&is_pine) > 100);
    assert!(middle(&|o| scrub(&o)) > 50);
}

/// [`mapped`], and a cell of the land cover around it.
fn mapped_near(x: f64) -> bool {
    (190.0..610.0).contains(&x)
}

#[test]
fn a_drawn_thicket_is_closed_on_steep_ground_too() {
    let closed = |rise: f64| {
        let v = Veg::on_mountain(
            project(),
            &|_, _| SHRUBS,
            OsmData::default(),
            ground(move |_, y| 1600.0 + rise * y),
            (1900.0, TreeLineFrom::DrawnWood),
        );
        ground_near_pines(&all(&v), (100.0, 100.0), (900.0, 300.0), 3.0)
    };
    // 0 and 42 degrees
    let (flat, steep) = (closed(0.0), closed(0.9));
    assert!(steep > flat - 0.03, "{steep} of {flat}");
}

#[test]
fn only_drawn_scrub_is_the_belt_where_a_map_draws_it() {
    // 1750 to 2350 m, the line at 1850 m
    let belt = |scrub: bool| {
        let v = Veg::on_mountain(
            project(),
            &move |x, _| if scrub && mapped(x) { SHRUBS } else { GRASS },
            OsmData::default(),
            rising(1750.0),
            (1850.0, TreeLineFrom::DrawnWood),
        );
        assert_eq!(v.mountain.as_ref().unwrap().has_drawn_belt(), scrub);
        // (the single low pines above the belt are another rule)
        all(&v)
            .into_iter()
            .filter(|o| is_pine(o) && !o.id.feature.starts_with("dwarf_pine/low"))
            .collect::<Vec<_>>()
    };
    let drawn = belt(true);
    assert!(drawn.len() > 1000);
    assert!(drawn.iter().all(|o| mapped_near(o.x)), "pine without scrub");
    // the scrub is pine up to the top of the map
    assert!(drawn.iter().any(|o| o.y > 950.0));
    // without scrub the belt is assumed: 150 m above the line (and 140 m for the wander, 50 for the transition)
    let assumed = belt(false);
    assert!(assumed.len() > 100, "{}", assumed.len());
    assert!(assumed.iter().all(|o| 1750.0 + 0.6 * o.y < 1850.0 + 340.0));
}

#[test]
fn the_assumed_belt_keeps_off_rock() {
    for from in [
        TreeLineFrom::DrawnWood,
        TreeLineFrom::TreeCover,
        TreeLineFrom::Profile,
    ] {
        let line = if from == TreeLineFrom::Profile {
            2000.0
        } else {
            1850.0
        };
        let v = Veg::on_mountain(
            project(),
            &|x, _| if mapped(x) { BARE } else { GRASS },
            OsmData::default(),
            ground(|_, y| line - 50.0 + 0.3 * y),
            (line, from),
        );
        let pines: Vec<_> = all(&v).into_iter().filter(is_pine).collect();
        assert!(pines.len() > 100, "{from:?}: {}", pines.len());
        for o in &pines {
            assert_eq!(v.surfaces.at(o.x, o.y), SurfaceClass::Grass, "{from:?}");
        }
    }
}

/// A plateau of `base_m` with a ridge of 60 m real along x = 500.
fn ridge(base_m: f64) -> Heightmap {
    ground(move |x, _| base_m + (60.0 - 0.8 * (x - 500.0).abs()).max(0.0))
}

#[test]
fn no_pine_stands_on_a_crest_without_drawn_scrub() {
    let pines_on_the_crest = |scrub: bool| {
        let mut osm = OsmData::default();
        if scrub {
            area(
                &mut osm,
                (300.0, 300.0),
                (700.0, 700.0),
                ("natural", "scrub"),
            );
        }
        let v = Veg::on_mountain(
            project(),
            &|_, _| GRASS,
            osm,
            ridge(1880.0),
            (1850.0, TreeLineFrom::TreeCover),
        );
        let mountain = v.mountain.as_ref().unwrap();
        assert!(mountain.is_crest((500.0, 500.0)));
        assert!(!mountain.is_crest((100.0, 500.0)));
        let (drawn, bare): (Vec<_>, Vec<_>) = all(&v)
            .into_iter()
            .filter(|o| is_pine(o) && mountain.is_crest((o.x, o.y)))
            .partition(|o| mountain.is_scrub((o.x, o.y)));
        (bare.len(), drawn.len())
    };
    assert_eq!(pines_on_the_crest(false), (0, 0));
    let (bare, drawn) = pines_on_the_crest(true);
    assert_eq!(bare, 0);
    assert!(drawn > 100, "{drawn}");
}

#[test]
fn pines_fill_the_gaps_between_the_last_trees() {
    // flat woods at three heights below the line of 1900 m: the wander is at most 60 m there
    let share = |height: f64| {
        let v = Veg::on_mountain(
            project(),
            &|_, _| TREES,
            OsmData::default(),
            ground(move |_, _| height),
            (1900.0, TreeLineFrom::DrawnWood),
        );
        let plants = all(&v);
        let trees = plants
            .iter()
            .filter(|o| o.id.feature.starts_with("forest:"))
            .count();
        assert!(trees > 200, "{trees}");
        pine_ground(&plants, (100.0, 100.0), (900.0, 900.0))
    };
    let (none, some, more) = (share(1530.0), share(1750.0), share(1820.0));
    assert!(none <= 0.0, "{none}");
    // half of 30 % in the middle, less the places that a tree or a dense stand has
    assert!((0.06..0.22).contains(&some), "{some}");
    assert!((some..0.32).contains(&more), "{more} after {some}");
}

#[test]
fn a_dense_measured_wood_has_no_gaps_for_pines() {
    // low enough that no place counts as above the line, wherever its height wanders
    let share = |percent: u8| {
        let mut v = Veg::on_mountain(
            project(),
            &|_, _| TREES,
            OsmData::default(),
            ground(|_, _| 1750.0),
            (1900.0, TreeLineFrom::DrawnWood),
        );
        measure_low_growth(&mut v, percent);
        pine_ground(&all(&v), (100.0, 100.0), (900.0, 900.0))
    };
    // no tree is thinned out at 90 %, so nothing is open; at 10 % the woods have gaps
    let (dense, open) = (share(90), share(10));
    assert!(dense <= 0.0, "{dense}");
    assert!(open > 0.02, "{open}");
}

#[test]
fn low_pines_above_the_belt_stand_in_hollows_only() {
    // waves of 200 m from crest to crest, 20 m high, well above the belt
    let waves = |x: f64| 2400.0 + 10.0 * (x / 200.0 * std::f64::consts::TAU).cos();
    let at = |code: u8| {
        let v = Veg::on_mountain(
            project(),
            &move |_, _| code,
            OsmData::default(),
            ground(|x, _| waves(x)),
            (1900.0, TreeLineFrom::DrawnWood),
        );
        all(&v)
    };
    let pines = at(GRASS);
    // 100 ha of the map, half of it hollows: at most 2 per hectare there
    assert!((20..=100).contains(&pines.len()), "{}", pines.len());
    for o in &pines {
        assert!(o.model.contains("pinusmugo_flat"), "{}", o.model);
        assert!(waves(o.x) < 2401.0, "{} at {}", waves(o.x), o.x);
    }
    assert_eq!(at(BARE), []);
}

#[test]
fn no_tree_stands_on_drawn_rock_near_the_line() {
    // the land cover sees trees everywhere, a map draws scree in the middle with trees and a row of them on it
    let trees_on_rock = |height: f64| {
        let frame = MapGeo::new(&project()).unwrap();
        let mut osm = OsmData::default();
        area(
            &mut osm,
            (300.0, 300.0),
            (700.0, 700.0),
            ("natural", "scree"),
        );
        for i in 0..20 {
            let at = (320.0 + 18.0 * f64::from(i), 400.0);
            put_node(
                &mut osm,
                &frame,
                1000 + i64::from(i),
                at,
                &[("natural", "tree")],
            );
        }
        for (id, x) in [(2000, 320.0), (2001, 680.0)] {
            put_node(&mut osm, &frame, id, (x, 600.0), &[]);
        }
        osm.ways.insert(
            99,
            Way {
                id: 99,
                nodes: vec![2000, 2001],
                tags: [("natural".to_owned(), "tree_row".to_owned())].into(),
            },
        );
        let v = Veg::on_mountain(
            project(),
            &|_, _| TREES,
            osm,
            ground(move |_, _| height),
            (1900.0, TreeLineFrom::DrawnWood),
        );
        let mountain = v.mountain.as_ref().unwrap();
        all(&v)
            .iter()
            .filter(|o| v.tag(o).kind == Kind::Tree && mountain.is_rock((o.x, o.y)))
            .count()
    };
    assert_eq!(trees_on_rock(1610.0), 0);
    assert_eq!(trees_on_rock(1850.0), 0);
    assert!(trees_on_rock(1590.0) > 20);
}

/// A tree cover file with low growth that says `percent` everywhere.
fn measure_low_growth(v: &mut Veg, percent: u8) {
    v.p.sources.tree_cover = vec![TreeCoverFile {
        path: "cover.tif".into(),
        attribution: "test".into(),
        licence: "CC0".into(),
        non_commercial: false,
        low_growth: true,
    }];
    let window = MapGeo::new(&v.p).unwrap().window(0.0).unwrap();
    let cover = TreeCover::from_fns(
        vec![(true, Box::new(move |_, _| percent))],
        window,
        0.000_02,
    );
    let measured = MeasuredCover::new(&v.p, &cover, &v.forest).unwrap();
    v.measured = Some(measured.with_belt(&v.p, &cover, None).unwrap());
}

#[test]
fn measured_low_growth_decides_the_belt() {
    let pines = |percent: u8, code: u8| {
        let mut v = Veg::on_mountain(
            project(),
            &move |x, _| if mapped(x) { code } else { GRASS },
            OsmData::default(),
            ground(|_, _| 1980.0),
            (1900.0, TreeLineFrom::DrawnWood),
        );
        measure_low_growth(&mut v, percent);
        let plants = all(&v);
        assert!(!plants.iter().any(|o| o.id.feature.starts_with("scrub:")));
        (
            pine_ground(&plants, (210.0, 100.0), (590.0, 900.0)),
            pine_ground(&plants, (650.0, 100.0), (950.0, 900.0)),
        )
    };
    // nothing measured: no pine and no ordinary scrub, drawn scrub or not; the few places of drawn scrub that count as
    // below or above the belt have their pine
    let (scrub, grass) = pines(0, SHRUBS);
    assert!(grass <= 0.0, "{grass}");
    assert!(scrub < 0.02, "{scrub}");
    // closed: pine on drawn scrub and beside it, but not on rock
    let (scrub, _) = pines(90, SHRUBS);
    assert!(scrub > 0.9, "{scrub}");
    let (rock, grass) = pines(90, BARE);
    assert!(grass > 0.9, "{grass}");
    assert!(rock <= 0.02, "{rock}");
}

#[test]
fn maps_without_such_a_line_have_no_mountain_ground() {
    let mountain = |p: Project, south_m: f64, line: (f64, TreeLineFrom)| {
        Veg::on_mountain(p, &|_, _| SHRUBS, OsmData::default(), rising(south_m), line).mountain
    };
    let profile = (2000.0, TreeLineFrom::Profile);
    assert!(mountain(project(), 1300.0, profile).is_none());
    assert!(mountain(project(), 1500.0, profile).is_some());
    let drawn = (1800.0, TreeLineFrom::DrawnWood);
    assert!(mountain(project(), 900.0, drawn).is_some());
    let mut dry = project();
    dry.climate = naves_core::climate::Climate::Dry;
    assert!(mountain(dry, 1500.0, drawn).is_none());
    let mut own = project();
    own.vegetation.bands = vec![BandSetting {
        below_m: 1800.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: BTreeMap::new(),
    }];
    assert!(mountain(own, 1500.0, (1800.0, TreeLineFrom::Bands)).is_none());
}

/// A map with everything of the mountain on it: wood, drawn scrub and scree, grass, from below the pines to above
/// the belt, on waves with crests and hollows.
fn everything() -> Veg {
    let mut osm = OsmData::default();
    area(
        &mut osm,
        (600.0, 100.0),
        (680.0, 980.0),
        ("natural", "scrub"),
    );
    area(
        &mut osm,
        (720.0, 300.0),
        (800.0, 900.0),
        ("natural", "scree"),
    );
    Veg::on_mountain(
        project(),
        &|x, y| match x {
            x if x < 500.0 && y < 450.0 => TREES,
            _ => GRASS,
        },
        osm,
        ground(|x, y| 1500.0 + 0.6 * y + 12.0 * (x / 60.0).sin() * (y / 45.0).cos()),
        (1750.0, TreeLineFrom::DrawnWood),
    )
}

#[test]
fn no_tile_with_a_pine_is_left_out() {
    let mut assumed = everything();
    // (the same map without the drawn scrub, so that the belt is assumed)
    assumed = Veg::on_mountain(
        project(),
        &|x, y| if x < 500.0 && y < 450.0 { TREES } else { GRASS },
        OsmData::default(),
        assumed.hm,
        (1750.0, TreeLineFrom::DrawnWood),
    );
    let mut measured = everything();
    measure_low_growth(&mut measured, 70);
    for (name, v) in [
        ("drawn", everything()),
        ("assumed", assumed),
        ("measured", measured),
    ] {
        let input = v.input();
        let fills = vegetation_fills(&input);
        let mut everywhere = vegetation_fills(&input);
        let mut skipped = 0;
        for area in &mut everywhere.areas {
            let tiles = area.tiles.take();
            skipped += tiles.map_or(0, |t| 16 - t.len());
        }
        assert!(skipped > 0, "{name}: no tile is skipped");
        let limited = place_fills(&input, &fills, None);
        assert!(
            limited.iter().filter(|o| is_pine(o)).count() > 300,
            "{name}"
        );
        assert_eq!(limited, place_fills(&input, &everywhere, None), "{name}");
    }
}

#[test]
fn the_plants_are_the_same_with_any_number_of_threads() {
    let with = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
        pool.build().unwrap().install(|| all(&everything()))
    };
    let one = with(1);
    assert!(one.iter().filter(|o| is_pine(o)).count() > 300);
    assert_eq!(one, with(5));
}
