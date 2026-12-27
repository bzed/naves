// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where rocks lie, how many and how deep (design 5.8), on synthetic maps.

#![expect(
    clippy::cast_possible_truncation,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use naves_core::climate::Climate;
use naves_core::forestry::ForestryInput;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{Override, PinnedEdit, leaned_axes};
use naves_core::osm::{GroundArea, OsmLand};
use naves_core::project::{Project, RockColour};
use naves_core::rocks::{
    BIG_ROCK_MODELS, Look, NaturalGrass, ROCK_PRESET, Rock, RockGround, RockInput, RockModel,
    STONE_MODELS, amount, apply_rock_edits, big_rock_shapes, big_rocks, ground_at, patch_factor,
    rock_report, stones, table, under_replaced_stones,
};
use naves_core::seat::{Seat, seat_lying};
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use naves_core::surround::{Earthwork, KeepKind, KeptShape, Outline, Surroundings};
use naves_core::vegetation::bands::{Band, Wander, effective_height_m};
use naves_core::vegetation::forest::Forest;

const CELL: f64 = 2.0;
const CELLS: u32 = 512;
const MAP: f64 = 1024.0;

/// Heights far from the tree line (1000 m) and the top of the belt (1300 m), which wander by up to 60 m.
const LOW: f64 = 100.0;
const BELOW: f64 = 500.0;
const BELT: f64 = 1150.0;
const ABOVE: f64 = 1600.0;

fn band(below_m: f64, trees: &[(&str, f64)], bushes: &[(&str, f64)]) -> Band {
    let own = |l: &[(&str, f64)]| l.iter().map(|&(n, s)| (n.to_owned(), s)).collect();
    Band {
        below_m,
        broadleaved: 0.0,
        density: 1.0,
        trees: own(trees),
        bushes: own(bushes),
    }
}

/// A heightmap of the function `h` of the map position.
fn terrain(h: impl Fn(f64, f64) -> f64) -> Heightmap {
    Heightmap {
        size: CELLS,
        cell_m: CELL as f32,
        h: (0..CELLS)
            .flat_map(|row| (0..CELLS).map(move |col| (col, row)))
            .map(|(col, row)| h(f64::from(col) * CELL, f64::from(row) * CELL) as f32)
            .collect(),
    }
}

struct World {
    project: Project,
    forest: Forest,
    surfaces: SurfaceGrid,
    surroundings: Surroundings,
    heightmap: Heightmap,
    earth_base: Heightmap,
    bands: Vec<Band>,
    grass: Option<NaturalGrass>,
}

impl World {
    /// Flat ground at `height` of one class, without forest.
    fn new(height: f64, class: SurfaceClass) -> World {
        let mut project = Project::new("r", 47.55, 12.975, MAP);
        project.scale.horizontal = 1.0;
        project.scale.height = 1.0;
        let flat = terrain(|_, _| height);
        World {
            project,
            forest: Forest::from_fn(CELLS, CELL, |_, _| false),
            surfaces: SurfaceGrid::from_fn(CELLS, CELL, |_, _| class),
            surroundings: Surroundings::default(),
            heightmap: flat.clone(),
            earth_base: flat,
            grass: None,
            bands: vec![
                band(1000.0, &[("picea", 1.0)], &[]),
                band(1300.0, &[], &[("picea", 1.0)]),
            ],
        }
    }

    fn set_terrain(&mut self, h: impl Fn(f64, f64) -> f64) {
        self.heightmap = terrain(h);
        self.earth_base = self.heightmap.clone();
    }

    fn all_forest(&mut self) {
        self.forest = Forest::from_fn(CELLS, CELL, |_, _| true);
    }

    fn keep(&mut self, kind: KeepKind, outline: Outline) {
        self.surroundings.kept.push(KeptShape {
            kind,
            outline,
            trees_m: 1.0,
            bushes_m: 1.0,
            crown_air_m: None,
            way: None,
        });
    }

    fn with<T>(&self, f: impl FnOnce(&RockInput<'_>) -> T) -> T {
        let frame = MapGeo::new(&self.project).expect("a frame");
        let earth = Earthwork::new(&self.earth_base, &self.heightmap);
        let conifer = |_: (f64, f64)| 1.0;
        let ground = ForestryInput {
            project: &self.project,
            osm: None,
            frame: &frame,
            forest: &self.forest,
            bands: &self.bands,
            earth: &earth,
            surfaces: &self.surfaces,
            surroundings: &self.surroundings,
            heightmap: &self.heightmap,
            conifer_share: &conifer,
        };
        let input = RockInput::new(&ground, Wander::of(&self.project));
        match &self.grass {
            Some(grass) => f(&input.with_natural_grass(grass)),
            None => f(&input),
        }
    }

    /// The amount without the patches at `at`.
    fn base(&self, at: (f64, f64)) -> Option<(f64, f64)> {
        let factor = patch_factor(self.project.vegetation.seed, at);
        (factor > 0.0).then(|| {
            let (s, b) = self.with(|i| amount(i, at));
            (s / factor, b / factor)
        })
    }

    /// The amount without the patches at the first of some places near `at` that lies in a patch.
    fn base_near(&self, at: (f64, f64)) -> (f64, f64) {
        (0..200)
            .find_map(|k| self.base((at.0 + f64::from(k % 20), at.1 + 7.0 * f64::from(k / 20))))
            .expect("a patch")
    }

    fn mean(&self) -> (f64, f64) {
        self.with(|input| {
            let n = 200_u32;
            let mut sum = (0.0, 0.0);
            for i in 0..n {
                for j in 0..n {
                    let at = (
                        (f64::from(i) + 0.5) * MAP / f64::from(n),
                        (f64::from(j) + 0.5) * MAP / f64::from(n),
                    );
                    let (s, b) = amount(input, at);
                    sum = (sum.0 + s, sum.1 + b);
                }
            }
            let count = f64::from(n * n);
            (sum.0 / count, sum.1 / count)
        })
    }

    fn big(&self) -> Vec<Rock> {
        self.with(big_rocks)
    }

    fn stones(&self, trunks: &[(f64, f64)]) -> Vec<Rock> {
        self.with(|i| stones(i, trunks, &[]))
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn assert_amount(found: (f64, f64), expected: (f64, f64)) {
    assert!(
        near(found.0, expected.0) && near(found.1, expected.1),
        "{found:?} is not {expected:?}"
    );
}

#[test]
fn the_table_of_the_design() {
    use RockGround as G;
    use SurfaceClass as C;
    for (ground, expected) in [
        (G::ForestLow, (4.0, 0.0)),
        (G::ForestHigh, (15.0, 0.2)),
        (G::Belt, (20.0, 0.5)),
        (G::HighGrass, (15.0, 0.7)),
        (G::HighRock, (40.0, 2.0)),
        (G::LowRock, (25.0, 1.0)),
        (G::HighSnow, (25.0, 2.0)),
        (G::SteepGrass, (3.0, 0.0)),
    ] {
        assert_amount(table(ground), expected);
    }
    let at = (500.0, 500.0);
    for (height, class, ground) in [
        (BELT, C::Grass, G::Belt),
        (BELT, C::Rock, G::Belt),
        (ABOVE, C::Grass, G::HighGrass),
        (ABOVE, C::Rock, G::HighRock),
        (ABOVE, C::Snow, G::HighSnow),
        (BELOW, C::Rock, G::LowRock),
    ] {
        let w = World::new(height, class);
        assert_eq!(
            w.with(|i| ground_at(i, at)),
            Some(ground),
            "{height} {class:?}"
        );
        assert_amount(w.base_near(at), table(ground));
    }
    // open grass steeper than 25 degrees below the tree line
    let mut w = World::new(BELOW, C::Grass);
    w.set_terrain(|x, _| 200.0 + x * 30_f64.to_radians().tan());
    assert_eq!(
        w.with(|i| ground_at(i, (400.0, 500.0))),
        Some(G::SteepGrass)
    );
    assert_amount(w.base_near((400.0, 500.0)), (3.0, 0.0));
}

#[test]
fn more_rocks_higher_in_the_forest() {
    let mut w = World::new(LOW, SurfaceClass::ForestConifer);
    w.all_forest();
    // a gentle rise from 100 m to about 870 m, over 1 km
    w.set_terrain(|x, _| 100.0 + 0.75 * x);
    let wander = Wander::of(&w.project);
    let effective = |at: (f64, f64)| effective_height_m(&w.heightmap, &w.project.scale, at, wander);
    // the lowest forest of the map, at the height the tree line sees it
    let low = (0..CELLS)
        .step_by(4)
        .flat_map(|col| (0..CELLS).step_by(4).map(move |row| (col, row)))
        .map(|(col, row)| effective(((f64::from(col) + 0.5) * CELL, (f64::from(row) + 0.5) * CELL)))
        .fold(f64::INFINITY, f64::min);
    let search = 0..800;
    for x in [60.0, 300.0, 500.0, 700.0, 950.0] {
        for y in [100.0, 500.0, 900.0] {
            let at = search
                .clone()
                .map(|k| (x + f64::from(k % 20), y + 3.0 * f64::from(k / 20)))
                .find(|&at| w.base(at).is_some())
                .expect("a patch");
            let found = w.base(at).expect("a patch");
            // linear between 4 and 15 stones and 0 and 0.2 big rocks
            let share = (effective(at) - low) / (1000.0 - low);
            assert!(
                ((found.0 - 4.0) / 11.0 - share).abs() < 0.008,
                "{at:?} {found:?} {share}"
            );
            assert!(
                (found.1 / 0.2 - share).abs() < 0.008,
                "{at:?} {found:?} {share}"
            );
        }
    }
}

#[test]
fn more_above_the_belt_than_below_on_rock() {
    let above = World::new(ABOVE, SurfaceClass::Rock).mean();
    let below = World::new(BELOW, SurfaceClass::Rock).mean();
    assert!(
        above.0 > below.0 * 1.4 && above.1 > below.1 * 1.8,
        "{above:?} {below:?}"
    );
}

#[test]
fn none_in_fields_meadows_settlements_water() {
    use SurfaceClass as C;
    for class in [
        C::Farmland,
        C::Meadow,
        C::Settlement,
        C::WaterBed,
        C::Orchard,
        C::Tarmac,
        C::Soil,
        C::Sand,
        // flat grass below the tree line
        C::Grass,
    ] {
        for height in [BELOW, ABOVE] {
            if height > BELOW && class == C::Grass {
                continue;
            }
            let w = World::new(height, class);
            assert_amount(w.mean(), (0.0, 0.0));
            assert!(w.big().is_empty() && w.stones(&[]).is_empty(), "{class:?}");
        }
    }
}

#[test]
fn twice_as_many_below_a_rock_face() {
    let mut w = World::new(BELOW, SurfaceClass::Rock);
    // flat, then a face of 60 degrees from x = 500 to 530, flat again
    w.set_terrain(|x, _| BELOW + (x - 500.0).clamp(0.0, 30.0) * 60_f64.to_radians().tan());
    assert_amount(w.base_near((300.0, 500.0)), (25.0, 1.0));
    assert_amount(w.base_near((470.0, 500.0)), (50.0, 2.0));
    // above the face there is no slope above
    assert_amount(w.base_near((600.0, 500.0)), (25.0, 1.0));
}

#[test]
fn the_patches_keep_the_mean() {
    let w = World::new(BELOW, SurfaceClass::Rock);
    let (s, b) = w.mean();
    assert!(
        (s / 25.0 - 1.0).abs() < 0.05 && (b - 1.0).abs() < 0.05,
        "{s} {b}"
    );
    let factors: Vec<f64> = (0..4000)
        .map(|k| patch_factor(1, (f64::from(k % 80) * 13.0, f64::from(k / 80) * 17.0)))
        .collect();
    assert!(factors.iter().all(|f| (0.0..=3.0).contains(f)));
    assert!(factors.iter().any(|f| *f <= 0.0) && factors.iter().any(|f| *f > 2.5));
}

/// The distance of `p` to the outline of `r`; 0 inside.
fn distance(r: &Rock, p: (f64, f64)) -> f64 {
    let o = r.model.shape.outline(r.at, r.yaw, r.scale);
    let sides: Vec<_> = o.iter().zip(o.iter().cycle().skip(1)).collect();
    let crosses = sides
        .iter()
        .map(|&(a, b)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0))
        .collect::<Vec<_>>();
    if crosses.iter().all(|c| *c <= 0.0) || crosses.iter().all(|c| *c >= 0.0) {
        return 0.0;
    }
    sides
        .iter()
        .map(|&(a, b)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn none_on_a_road_or_in_a_view() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    w.keep(
        KeepKind::Road,
        Outline::Strip {
            line: vec![(0.0, 300.0), (MAP, 300.0)],
            half_m: 3.0,
        },
    );
    w.keep(
        KeepKind::PowerLine,
        Outline::Strip {
            line: vec![(0.0, 800.0), (MAP, 800.0)],
            half_m: 0.0,
        },
    );
    w.keep(
        KeepKind::StandView,
        Outline::Ring {
            outer: vec![
                (400.0, 500.0),
                (500.0, 500.0),
                (500.0, 600.0),
                (400.0, 600.0),
            ],
            holes: Vec::new(),
        },
    );
    // a lot and a forest object, each with a corner that no rock may reach
    for (kind, x) in [(KeepKind::Lot, 700.0), (KeepKind::ForestObject, 850.0)] {
        w.keep(
            kind,
            Outline::Ring {
                outer: vec![(x, 500.0), (x + 60.0, 500.0), (x + 60.0, 560.0), (x, 560.0)],
                holes: Vec::new(),
            },
        );
    }
    let (big, small) = (w.big(), w.stones(&[]));
    for r in big.iter().chain(&small) {
        for x in [700.0, 850.0] {
            let inside = (0..=60).any(|k| {
                let k = f64::from(k);
                [
                    (x + k, 500.0),
                    (x + k, 560.0),
                    (x, 500.0 + k),
                    (x + 60.0, 500.0 + k),
                ]
                .iter()
                .any(|&p| distance(r, p) <= 0.0)
            });
            let covers = (x..x + 60.0).contains(&r.at.0) && (500.0..560.0).contains(&r.at.1);
            assert!(!inside && !covers, "{r:?}");
        }
    }
    assert!(big.len() > 100 && small.len() > 1000);
    let road = |r: &Rock, margin: f64| {
        (0..=2048).all(|k| distance(r, (f64::from(k) * 0.5, 300.0)) >= 3.0 + margin)
    };
    assert!(big.iter().all(|r| road(r, 4.0)));
    assert!(small.iter().all(|r| road(r, 1.0)));
    let line = |r: &Rock| (0..=2048).all(|k| distance(r, (f64::from(k) * 0.5, 800.0)) > 1.0);
    assert!(big.iter().all(line));
    assert!(!small.iter().all(line), "stones may lie under a line");
    let in_view = |r: &Rock| (400.0..=500.0).contains(&r.at.0) && (500.0..=600.0).contains(&r.at.1);
    assert!(!big.iter().any(in_view));
    assert!(small.iter().any(in_view), "stones may lie in a view");
}

#[test]
fn no_rock_stands_in_front_of_a_door() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    // the 2 m of ground in front of the doors of a long house, across the middle of the map
    let (east, north) = (100.0, 500.0);
    w.keep(
        KeepKind::Entrance,
        Outline::Ring {
            outer: vec![
                (east, north),
                (900.0, north),
                (900.0, north + 2.0),
                (east, north + 2.0),
            ],
            holes: Vec::new(),
        },
    );
    let (big, small) = (w.big(), w.stones(&[]));
    assert!(big.len() > 100 && small.len() > 1000);
    let mut near = 0;
    for r in big.iter().chain(&small) {
        // only the rocks that could reach the front are worth looking at
        if !(east..900.0).contains(&r.at.0) || !(north - 20.0..north + 22.0).contains(&r.at.1) {
            continue;
        }
        near += 1;
        for k in 0..=1600 {
            for y in [north, north + 2.0] {
                let p = (east + f64::from(k) * 0.5, y);
                assert!(distance(r, p) > 0.0, "{p:?} of the front is in {r:?}");
            }
        }
        let covers = (east..900.0).contains(&r.at.0) && (north..north + 2.0).contains(&r.at.1);
        assert!(!covers, "{r:?}");
    }
    assert!(near > 0, "no rock near the front at all");
}

#[test]
fn big_rocks_stay_off_moved_ground() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    w.heightmap = terrain(|x, _| if x < 512.0 { ABOVE } else { ABOVE + 3.0 });
    let big = w.big();
    assert!(!big.is_empty() && big.iter().all(|r| r.at.0 < 514.0));
    assert!(w.stones(&[]).iter().any(|r| r.at.0 > 520.0));
}

/// The point `(x, y, z)` of a model seated by `seat` at `at`, as (east, height, north).
fn world(seat: &Seat, at: (f64, f64), yaw: f64, scale: f64, p: [f64; 3]) -> [f64; 3] {
    let axes = leaned_axes(yaw, scale, seat.tilt);
    let mut out = [at.0, seat.zero_m, at.1];
    for (axis, value) in axes.iter().zip(p) {
        for (o, a) in out.iter_mut().zip(axis) {
            *o += a * value;
        }
    }
    out
}

/// The eight corners of the box of a model.
fn corners(model: &RockModel) -> impl Iterator<Item = [f64; 3]> {
    let (low, high) = (model.shape.min, model.shape.max);
    (0..8_usize)
        .map(move |k| std::array::from_fn(|i| if k & (1 << i) == 0 { low[i] } else { high[i] }))
}

/// How far the highest bottom corner stands above the ground; below 0 when all are in the ground.
fn hang(
    model: &RockModel,
    seat: &Seat,
    at: (f64, f64),
    yaw: f64,
    scale: f64,
    hm: &Heightmap,
) -> f64 {
    corners(model)
        .filter(|c| c[1] <= model.shape.min[1])
        .map(|c| {
            let p = world(seat, at, yaw, scale, c);
            p[1] - hm.sample_game(p[0], p[2])
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

#[test]
fn no_bottom_corner_hangs_on_a_steep_slope() {
    let at = (500.0, 500.0);
    let lean = 25_f64.to_radians();
    for (models, degrees) in [
        (&STONE_MODELS[..], 40_f64),
        (&STONE_MODELS[..], 45.0),
        (&BIG_ROCK_MODELS[..], 35.0),
    ] {
        let hm = terrain(|x, _| 200.0 + x * degrees.to_radians().tan());
        for model in models {
            let height = model.shape.max[1] - model.shape.min[1];
            // the least share of its height by which the middle of its top stands out of the ground
            let mut shows = f64::INFINITY;
            for turn in 0..72 {
                let yaw = f64::from(turn) * 5_f64.to_radians();
                for scale in [0.7, 1.0, 1.3] {
                    let sink = model.zero_sink_m * scale;
                    let mut seat = seat_lying(&model.shape, at, yaw, scale, lean, sink, &hm);
                    assert!((seat.tilt.angle - lean).abs() < 1e-9);
                    let gap = hang(model, &seat, at, yaw, scale, &hm);
                    assert!(gap <= 1e-3, "{} {degrees} {turn} {scale} {gap}", model.path);
                    // with the most extra depth a rock can draw
                    seat.zero_m -= 0.1 * height * scale;
                    let middle = |i: usize| f64::midpoint(model.shape.min[i], model.shape.max[i]);
                    let top = world(
                        &seat,
                        at,
                        yaw,
                        scale,
                        [middle(0), model.shape.max[1], middle(2)],
                    );
                    let out = top[1] - hm.sample_game(top[0], top[2]);
                    shows = shows.min(out / (height * scale));
                }
            }
            if models.len() == STONE_MODELS.len() {
                assert!(shows > MIN_SHOWS, "{} {degrees} {shows}", model.path);
            }
        }
    }
}

/// The least share of its height that any stone still shows.
const MIN_SHOWS: f64 = 0.35;

#[test]
fn no_hanging_edge_on_40_degrees() {
    let mut w = World::new(BELOW, SurfaceClass::Rock);
    w.set_terrain(|x, _| 200.0 + x * 40_f64.to_radians().tan());
    let small = w.stones(&[]);
    assert!(small.len() > 500, "{}", small.len());
    assert_eq!(w.big(), Vec::new(), "too steep for big rocks");
    let hm = &w.heightmap;
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    // the terrain is flat beyond its last sample, so the border does not count
    for r in small.iter().filter(|r| (10.0..1010.0).contains(&r.at.0)) {
        assert!((r.seat.tilt.angle - 25_f64.to_radians()).abs() < 1e-9);
        let gap = hang(r.model, &r.seat, r.at, r.yaw, r.scale, hm);
        assert!(gap <= 1e-3, "{gap} {r:?}");
        // the extra depth comes on top of what the ground at the zero and the corners need
        let grounded = hm.sample_game(r.at.0, r.at.1).min(r.seat.zero_m - gap);
        let extra =
            (grounded - r.seat.zero_m) / ((r.model.shape.max[1] - r.model.shape.min[1]) * r.scale);
        least = least.min(extra);
        most = most.max(extra);
    }
    assert!((0.0..0.005).contains(&least.abs()), "{least}");
    assert!((0.095..=0.101).contains(&most), "{most}");
}

#[test]
fn slopes_end_the_rocks_at_35_and_45_degrees() {
    let on = |degrees: f64| {
        let mut w = World::new(BELOW, SurfaceClass::Rock);
        w.project.rocks.density = 4.0;
        w.set_terrain(|x, _| 200.0 + x * degrees.to_radians().tan());
        // the terrain is flat beyond its last sample, so the border does not count
        let inside = |v: Vec<Rock>| {
            v.iter()
                .filter(|r| (10.0..1010.0).contains(&r.at.0))
                .count()
        };
        (inside(w.big()), inside(w.stones(&[])))
    };
    let (big, _) = on(34.0);
    assert!(big > 100, "{big}");
    let (big, small) = on(36.0);
    assert!(big == 0 && small > 1000, "{big} {small}");
    let (_, small) = on(44.0);
    assert!(small > 1000, "{small}");
    assert_eq!(on(46.0), (0, 0));
}

#[test]
fn size_turn_and_depth_vary() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    let small = w.stones(&[]);
    let range = |f: &dyn Fn(&Rock) -> f64| {
        small
            .iter()
            .map(f)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            })
    };
    let scale = range(&|r| r.scale);
    assert!(
        scale.0 >= 0.7 && scale.0 < 0.71 && scale.1 <= 1.3 && scale.1 > 1.29,
        "{scale:?}"
    );
    let yaw = range(&|r| r.yaw);
    assert!(
        yaw.0 >= 0.0 && yaw.0 < 0.1 && yaw.1 < 6.29 && yaw.1 > 6.18,
        "{yaw:?}"
    );
    let depth = range(&|r| {
        (ABOVE - r.seat.zero_m) / ((r.model.shape.max[1] - r.model.shape.min[1]) * r.scale)
    });
    assert!(
        depth.0.abs() < 0.001 && depth.1 > 0.099 && depth.1 <= 0.1 + 1e-6,
        "{depth:?}"
    );
}

#[test]
fn a_leaning_rock_keeps_its_distance() {
    let mut w = World::new(BELOW, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    // the ground rises to the east, so rocks lean west, over what lies below them
    w.set_terrain(|x, _| 200.0 + x * 30_f64.to_radians().tan());
    w.keep(
        KeepKind::Road,
        Outline::Strip {
            line: vec![(500.0, 0.0), (500.0, MAP)],
            half_m: 3.0,
        },
    );
    w.keep(
        KeepKind::Building,
        Outline::Ring {
            outer: vec![(200.0, 0.0), (240.0, 0.0), (240.0, MAP), (200.0, MAP)],
            holes: Vec::new(),
        },
    );
    for (rocks, margin) in [(w.big(), 4.0), (w.stones(&[]), 1.0)] {
        assert!(rocks.len() > 100);
        for r in rocks {
            for c in corners(r.model) {
                let [x, _, _] = world(&r.seat, r.at, r.yaw, r.scale, c);
                assert!((x - 500.0).abs() >= 3.0 + margin - 1e-6, "road {x} {r:?}");
                assert!(!(200.0..=240.0).contains(&x), "building {x} {r:?}");
            }
        }
    }
}

#[test]
fn a_rock_face_counts_from_40_degrees_and_40_m() {
    // flat, then a face that rises from x = 500 to 560
    let face = |degrees: f64, x: f64| {
        let mut w = World::new(BELOW, SurfaceClass::Rock);
        w.set_terrain(|x, _| BELOW + (x - 500.0).clamp(0.0, 60.0) * degrees.to_radians().tan());
        // along the face, at the same distance from it
        (0..400)
            .find_map(|k| w.base((x, 100.0 + f64::from(k))))
            .expect("a patch")
            .0
    };
    assert!(near(face(60.0, 464.0), 50.0), "36 m");
    assert!(near(face(60.0, 454.0), 25.0), "46 m");
    assert!(near(face(42.0, 480.0), 50.0), "42 degrees");
    assert!(near(face(38.0, 480.0), 25.0), "38 degrees");
}

#[test]
fn grass_gets_stones_above_25_degrees() {
    let ground = |degrees: f64| {
        let mut w = World::new(BELOW, SurfaceClass::Grass);
        w.set_terrain(|x, _| 200.0 + x * degrees.to_radians().tan());
        w.with(|i| ground_at(i, (400.0, 500.0)))
    };
    assert_eq!(ground(24.0), None);
    assert_eq!(ground(26.0), Some(RockGround::SteepGrass));
}

#[test]
fn a_monolith_lies_1_5_m_deep_and_shows_40_percent_of_its_height() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    let big = w.big();
    let monoliths: Vec<_> = big
        .iter()
        .filter(|r| r.model.path.contains("monolith"))
        .collect();
    assert!(monoliths.len() > 20);
    for r in &monoliths {
        let [_, bottom, _] = r.model.shape.min;
        let [_, top, _] = r.model.shape.max;
        let height = top - bottom;
        let depth = (ABOVE - r.seat.zero_m) / r.scale;
        assert!(
            (1.5 - 1e-6..=1.5 + 0.1 * height + 1e-6).contains(&depth),
            "{depth}"
        );
        let shows = (top - depth) / height;
        assert!((0.36..=0.5).contains(&shows), "{shows}");
        assert!((0.7..=1.3).contains(&r.scale));
    }
    for r in big.iter().filter(|r| r.model.path.contains("apart1")) {
        assert!((ABOVE - r.seat.zero_m) / r.scale >= 1.8 - 1e-6);
    }
}

#[test]
fn snow_gets_snowy_stones() {
    let w = World::new(ABOVE, SurfaceClass::Snow);
    let mut cold = World::new(BELOW, SurfaceClass::ForestConifer);
    cold.all_forest();
    cold.project.climate = Climate::Cold;
    cold.project.rocks.density = 4.0;
    for rocks in [w.stones(&[]), w.big(), cold.stones(&[])] {
        assert_ne!(rocks, Vec::new());
        for r in rocks {
            assert!(r.model.look == Look::Snow && r.model.path.contains("\\snow_"));
        }
    }
}

#[test]
fn the_look_follows_the_ground_and_the_climate() {
    let mut forest = World::new(BELOW, SurfaceClass::ForestConifer);
    forest.all_forest();
    forest.project.rocks.density = 4.0;
    let mossy = forest.stones(&[]);
    assert!(!mossy.is_empty() && mossy.iter().all(|r| r.model.look == Look::Mossy));
    forest.project.climate = Climate::Dry;
    let bare = forest.stones(&[]);
    assert!(!bare.is_empty() && bare.iter().all(|r| r.model.look == Look::Bare));
    let high = World::new(ABOVE, SurfaceClass::Rock);
    assert!(high.stones(&[]).iter().all(|r| r.model.look == Look::Bare));
    let grey = high.big();
    assert!(!grey.is_empty() && grey.iter().all(|r| r.model.look == Look::Grey));
}

/// The number of a `stoneN` model.
fn stone_number(r: &Rock) -> u32 {
    let name = r.model.path.rsplit('\\').next().unwrap_or_default();
    name.trim_start_matches("snow_")
        .trim_start_matches("stone")
        .trim_end_matches(".p3d")
        .trim_end_matches("_moss")
        .parse()
        .expect("a stone")
}

#[test]
fn a_bright_map_has_wall_rocks_and_the_grey_stones() {
    let mut high = World::new(ABOVE, SurfaceClass::Rock);
    let grey = high.stones(&[]);
    assert!(grey.iter().any(|r| stone_number(r) <= 5));
    high.project.rocks.colour = RockColour::Bright;
    let big = high.big();
    let is = |name: &str| big.iter().filter(|r| r.model.path == name).count();
    let walls = [
        "dz\\rocks_bliss\\rock_wallh4.p3d",
        "dz\\rocks_bliss\\rock_wallh6.p3d",
    ];
    assert!(walls.iter().all(|w| is(w) > 0));
    assert_eq!(walls.iter().map(|w| is(w)).sum::<usize>(), big.len());
    let bare = high.stones(&[]);
    assert!(!bare.is_empty(), "no bare placed");
    assert!(bare.iter().all(|r| stone_number(r) >= 6), "dark stones");
    // the forest keeps its mossy stones
    let mut forest = World::new(BELOW, SurfaceClass::ForestConifer);
    forest.all_forest();
    forest.project.rocks.colour = RockColour::Bright;
    forest.project.rocks.density = 4.0;
    let mossy = forest.stones(&[]);
    assert!(!mossy.is_empty() && mossy.iter().all(|r| r.model.look == Look::Mossy));
    forest.project.climate = Climate::Dry;
    let dry = forest.stones(&[]);
    assert!(!dry.is_empty() && dry.iter().all(|r| stone_number(r) >= 6));
}

/// The wall rocks have no snow version: under snow a bright map keeps the snowy bright rocks and stones.
#[test]
fn a_bright_map_under_snow_keeps_the_snow_models() {
    let mut snow = World::new(ABOVE, SurfaceClass::Snow);
    snow.project.rocks.colour = RockColour::Bright;
    let big = snow.big();
    assert!(!big.is_empty(), "no big placed");
    assert!(
        big.iter()
            .all(|r| r.model.path.contains("\\snow_rock_bright_"))
    );
    assert!(snow.stones(&[]).iter().all(|r| r.model.look == Look::Snow));
}

/// The points on the visible rim of a rock at the height of its zero: the middles of the sides of its box, and
/// points towards the corners at 70 %, as the mesh does not fill the corners.
fn rim(model: &RockModel) -> [[f64; 3]; 8] {
    let ([x0, _, z0], [x1, _, z1]) = (model.shape.min, model.shape.max);
    let (mx, mz) = (f64::midpoint(x0, x1), f64::midpoint(z0, z1));
    let c = |x: f64, z: f64| [mx + (x - mx) * 0.7, 0.0, mz + (z - mz) * 0.7];
    [
        [x0, 0.0, mz],
        [x1, 0.0, mz],
        [mx, 0.0, z0],
        [mx, 0.0, z1],
        c(x0, z0),
        c(x1, z0),
        c(x0, z1),
        c(x1, z1),
    ]
}

/// How far the ground lies below the ground plane of the rock, at the worst point of its rim.
fn drop_m(r: &Rock, hm: &Heightmap) -> f64 {
    rim(r.model)
        .into_iter()
        .map(|p| {
            let p = world(&r.seat, r.at, r.yaw, r.scale, p);
            p[1] - hm.sample_game(p[0], p[2])
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

#[test]
fn no_rock_hangs_its_rim_over_a_ledge() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.set_terrain(|x, _| ABOVE - if (x % 80.0) >= 40.0 { 4.0 } else { 0.0 });
    w.project.rocks.density = 4.0;
    for colour in [RockColour::Grey, RockColour::Bright] {
        w.project.rocks.colour = colour;
        let rocks: Vec<Rock> = w.big().into_iter().chain(w.stones(&[])).collect();
        assert!(rocks.iter().any(|r| r.id.to_string().contains("big")));
        for r in &rocks {
            let depth = -r.model.shape.min[1] * r.scale;
            let most = f64::max(0.5 * depth, 0.6);
            let drop = drop_m(r, &w.heightmap);
            assert!(
                drop <= most + 0.01,
                "{drop} under {} at {:?}",
                r.model.path,
                r.at
            );
        }
    }
}

#[test]
fn wall_rocks_stand_on_a_plain_35_degree_slope() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    let rise = 34.9_f64.to_radians().tan();
    w.set_terrain(|x, _| ABOVE + (x - 512.0) * rise);
    w.project.rocks.density = 4.0;
    w.project.rocks.colour = RockColour::Bright;
    let big = w.big();
    for name in ["rock_wallh4", "rock_wallh6"] {
        let found = big.iter().filter(|r| r.model.path.contains(name)).count();
        assert!(found > 20, "{name}: {found} of {}", big.len());
    }
}

/// The wall rocks overhang at their widest section: they are sunk as far as leaves 2.5 m of the smallest one in sight
/// on flat ground.
#[test]
fn wall_rocks_are_sunk_and_still_show_2_5_m() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    w.project.rocks.colour = RockColour::Bright;
    let big = w.big();
    for (name, sink) in [("rock_wallh4", 1.0), ("rock_wallh6", 0.89)] {
        let rocks: Vec<&Rock> = big.iter().filter(|r| r.model.path.contains(name)).collect();
        assert!(rocks.len() > 20, "{name}: {}", rocks.len());
        for r in rocks {
            let [_, bottom, _] = r.model.shape.min;
            let [_, top, _] = r.model.shape.max;
            let deep = (w.heightmap.sample_game(r.at.0, r.at.1) - r.seat.zero_m) / r.scale;
            // and up to a tenth of the height at random
            let most = sink + 0.1 * (top - bottom);
            assert!((sink - 1e-3..=most + 1e-3).contains(&deep), "{name} {deep}");
            assert!((top - r.model.zero_sink_m) * 0.7 >= 2.5, "{name}");
        }
    }
}

#[test]
fn each_model_has_a_greatest_scale() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    w.project.rocks.colour = RockColour::Bright;
    let big = w.big();
    let greatest = |name: &str| {
        big.iter()
            .filter(|r| r.model.path.contains(name))
            .map(|r| r.scale)
            .fold(0.0, f64::max)
    };
    let six = greatest("rock_wallh6");
    assert!(six > 0.89 && six <= 0.9, "{six}");
    let four = greatest("rock_wallh4");
    assert!(four > 1.25 && four <= 1.3, "{four}");
}

#[test]
fn no_edge_of_a_big_rock_crosses_moved_ground() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 4.0;
    // strips 2 m wide where the ground was 5 m higher before the earthworks
    w.earth_base = terrain(|x, _| ABOVE + if (x % 48.0) < 2.0 { 5.0 } else { 0.0 });
    let big = w.big();
    assert!(!big.is_empty(), "no big placed");
    let earth = Earthwork::new(&w.earth_base, &w.heightmap);
    for r in &big {
        let outline = leaned_outline_of(r);
        for (from, to) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            for k in 0..=64 {
                let t = f64::from(k) / 64.0;
                let p = (from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1));
                assert!(earth.moved_m(p) <= 1.0, "{} at {:?}", r.model.path, r.at);
            }
        }
    }
}

#[test]
fn the_table_of_models() {
    assert_eq!(STONE_MODELS.len(), 20);
    assert_eq!(BIG_ROCK_MODELS.len(), 14);
}

#[test]
fn a_map_without_a_tree_line() {
    let mut w = World::new(ABOVE, SurfaceClass::ForestConifer);
    w.all_forest();
    w.bands.clear();
    assert_amount(w.base_near((500.0, 500.0)), (4.0, 0.0));
    assert_ne!(w.stones(&[]), Vec::new());
    assert_eq!(w.big(), Vec::new());
}

#[test]
fn stones_between_the_trunks() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 2.0;
    let trunks: Vec<(f64, f64)> = (0..256)
        .flat_map(|i| (0..256).map(move |j| (f64::from(i) * 4.0, f64::from(j) * 4.0)))
        .collect();
    let small = w.stones(&trunks);
    assert!(small.len() > 100);
    assert!(w.stones(&[]).len() > small.len());
    for r in &small {
        let o = r.model.shape.outline(r.at, r.yaw, r.scale);
        let middle = (
            o.iter().map(|p| p.0).sum::<f64>() / 4.0,
            o.iter().map(|p| p.1).sum::<f64>() / 4.0,
        );
        let ([x0, _, z0], [x1, _, z1]) = (r.model.shape.min, r.model.shape.max);
        let half = (x1 - x0).max(z1 - z0) / 2.0 * r.scale;
        let nearest = trunks
            .iter()
            .map(|t| (t.0 - middle.0).hypot(t.1 - middle.1))
            .fold(f64::INFINITY, f64::min);
        assert!(nearest >= half + 0.3, "{nearest} {half}");
    }
}

#[test]
fn ids_name_the_tile_and_the_same_input_gives_the_same_rocks() {
    let w = World::new(ABOVE, SurfaceClass::Rock);
    let (big, small) = (w.big(), w.stones(&[]));
    assert_eq!(big, w.big());
    assert_eq!(small, w.stones(&[]));
    for (rocks, kind) in [(&big, "big"), (&small, "stone")] {
        let mut ids = std::collections::BTreeSet::new();
        for r in rocks {
            assert_eq!(r.id.preset, ROCK_PRESET);
            let tile = |v: f64| (v / 32.0).floor();
            assert_eq!(
                r.id.feature,
                format!("{kind}:{}:{}", tile(r.at.0), tile(r.at.1))
            );
            assert!(ids.insert(r.id.to_string()));
        }
    }
}

#[test]
fn a_change_in_one_place_moves_no_rock_elsewhere() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    let before = w.stones(&[]);
    w.keep(
        KeepKind::Road,
        Outline::Strip {
            line: vec![(100.0, 100.0), (200.0, 100.0)],
            half_m: 4.0,
        },
    );
    let after = w.stones(&[]);
    assert_ne!(before, after);
    let far = |v: &[Rock]| -> Vec<Rock> {
        v.iter()
            .filter(|r| !((60.0..240.0).contains(&r.at.0) && (60.0..140.0).contains(&r.at.1)))
            .cloned()
            .collect()
    };
    assert_eq!(far(&before), far(&after));
}

#[test]
fn density_0_is_none() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 0.0;
    assert!(w.big().is_empty() && w.stones(&[]).is_empty());
}

#[test]
fn the_number_follows_the_density() {
    let mut w = World::new(BELOW, SurfaceClass::Rock);
    let one = w.stones(&[]).len();
    // 25 per hectare on 105 ha
    assert!((2300..2950).contains(&one), "{one}");
    w.project.rocks.density = 2.0;
    let two = w.stones(&[]).len();
    assert!((4700..5800).contains(&two), "{two}");
}

#[test]
fn density_5_is_an_error() {
    let dir = tempfile::TempDir::new().expect("a folder");
    let mut p = Project::new("r", 47.55, 12.975, MAP);
    let text = |p: &Project| p.save(dir.path()).and_then(|()| Project::load(dir.path()));
    p.rocks.density = 4.0;
    p.rocks.colour = RockColour::Bright;
    assert_eq!(text(&p).expect("a valid project").rocks, p.rocks);
    let written = std::fs::read_to_string(dir.path().join("naves.toml")).expect("the file");
    assert!(written.contains("[rocks]") && written.contains("colour = \"bright\""));
    for density in [5.0, -0.1, f64::NAN] {
        p.rocks.density = density;
        let error = text(&p).expect_err("out of range").to_string();
        assert!(error.contains("rocks.density"), "{error}");
    }
}

const FOREIGN: &str = "dz\\structures\\walls\\wall.p3d";

fn pinned(id: &str, model: &str, at: (f64, f64), edit: Override) -> PinnedEdit {
    PinnedEdit {
        id: id.parse().expect("an id"),
        generated_model: model.to_owned(),
        generated_at: at,
        generated_yaw: 0.0,
        edit,
    }
}

fn open_rocks() -> (World, Vec<Rock>) {
    let world = World::new(ABOVE, SurfaceClass::Rock);
    let rocks = world.with(|input| stones(input, &[], &[]));
    assert!(rocks.len() > 100);
    (world, rocks)
}

#[test]
fn a_rock_moved_off_the_map_is_reported_where_it_was_moved_to() {
    let (world, rocks) = open_rocks();
    let rock = &rocks[0];
    let model = rock.model.path;
    let off = Override::Moved {
        x: -5.0,
        y: 100.0,
        yaw: 0.0,
    };
    // matched by its id, and by its place under an id that no rock has
    for id in [rock.id.to_string(), "rock/stone:999:999/0".to_owned()] {
        let edit = pinned(&id, model, rock.at, off.clone());
        let edited = apply_rock_edits(&rocks, &[edit], &world.heightmap);
        assert_eq!(edited.objects.objects.len(), rocks.len() - 1, "{id}");
        assert_eq!(edited.applied, [], "{id}");
        let orphans: Vec<_> = edited
            .orphans
            .iter()
            .map(|o| (o.id.to_string(), o.at))
            .collect();
        assert_eq!(orphans, [(id.clone(), (-5.0, 100.0))]);
    }
}

#[test]
fn an_edit_keeps_its_kind_of_rock() {
    let (world, rocks) = open_rocks();
    let foreign = Override::Replaced {
        model: FOREIGN.to_owned(),
    };
    // a big rock that is gone, with a model that is no rock in its place
    let gone = pinned(
        "rock/big:99:99/0",
        BIG_ROCK_MODELS[0].path,
        (500.0, 500.0),
        foreign,
    );
    let edited = apply_rock_edits(&[], &[gone], &world.heightmap);
    let shapes = big_rock_shapes(&edited);
    assert_eq!(shapes.len(), 1);
    assert_eq!((shapes[0].trees_m, shapes[0].bushes_m), (3.0, 3.0));
    // a stone with a big rock in its place
    let stone = &rocks[0];
    let replaced = pinned(
        &stone.id.to_string(),
        stone.model.path,
        stone.at,
        Override::Replaced {
            model: BIG_ROCK_MODELS[0].path.to_owned(),
        },
    );
    let replaced = PinnedEdit {
        generated_yaw: stone.yaw,
        ..replaced
    };
    let edited = apply_rock_edits(&rocks, std::slice::from_ref(&replaced), &world.heightmap);
    assert_eq!(big_rock_shapes(&edited).len(), 1);
    assert_eq!(
        world
            .with(|input| rock_report(input, &edited))
            .big_rocks
            .total,
        1
    );
    // and what it covers is known from the edit alone, before the stones are placed
    let under = under_replaced_stones(&[replaced], &world.heightmap);
    assert_eq!(under, big_rock_shapes(&edited));
}

/// Whether `p` lies in the rectangle `outline`, grown by `margin`.
fn in_outline(outline: [(f64, f64); 4], p: (f64, f64), margin: f64) -> bool {
    let [start, along_end, _, side_end] = outline;
    [along_end, side_end].into_iter().all(|to| {
        let side = (to.0 - start.0, to.1 - start.1);
        let length = side.0.hypot(side.1);
        let along = ((p.0 - start.0) * side.0 + (p.1 - start.1) * side.1) / length;
        (-margin..=length + margin).contains(&along)
    })
}

/// The rectangle along the yaw of a rock that holds its leaned box.
fn leaned_outline_of(r: &Rock) -> [(f64, f64); 4] {
    let (sin, cos) = r.yaw.sin_cos();
    let (mut x, mut z) = (
        (f64::INFINITY, f64::NEG_INFINITY),
        (f64::INFINITY, f64::NEG_INFINITY),
    );
    for c in corners(r.model) {
        let p = world(&r.seat, r.at, r.yaw, r.scale, c);
        let (east, north) = (p[0] - r.at.0, p[2] - r.at.1);
        let (across, ahead) = (east * cos - north * sin, east * sin + north * cos);
        x = (x.0.min(across), x.1.max(across));
        z = (z.0.min(ahead), z.1.max(ahead));
    }
    [(x.0, z.0), (x.1, z.0), (x.1, z.1), (x.0, z.1)]
        .map(|(x, z)| (r.at.0 + x * cos + z * sin, r.at.1 + z * cos - x * sin))
}

#[test]
fn stones_keep_off_the_feet_of_bushes() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 2.0;
    let bushes: Vec<(f64, f64)> = (0..256)
        .flat_map(|i| (0..256).map(move |j| (f64::from(i) * 4.0, f64::from(j) * 4.0)))
        .collect();
    let small = w.with(|i| stones(i, &[], &bushes));
    assert!(small.len() > 100, "{}", small.len());
    assert!(w.stones(&[]).len() > small.len());
    for r in &small {
        let outline = leaned_outline_of(r);
        let near = bushes.iter().find(|&&b| in_outline(outline, b, 0.3 - 1e-9));
        assert_eq!(near, None, "{r:?}");
    }
}

#[test]
fn a_ledge_in_a_face_gets_the_ledges_share() {
    let flat = World::new(BELOW, SurfaceClass::Rock);
    let mut face = World::new(BELOW, SurfaceClass::Rock);
    // no tree line: the face climbs high
    face.bands = Vec::new();
    // in every tile of 32 m, 8 m of ledge and 24 m of a face of 60 degrees
    let rise = 60_f64.to_radians().tan();
    face.set_terrain(|x, _| {
        let along = x % 32.0;
        100.0 + rise * (24.0 * (x / 32.0).floor() + (along - 8.0).max(0.0))
    });
    let (on_flat, on_ledges) = (flat.stones(&[]).len(), face.stones(&[]).len());
    // the ledges are a quarter of the ground, and lie below a face, which doubles the number
    assert!(
        on_ledges * 10 < on_flat * 7 && on_ledges * 10 > on_flat,
        "{on_ledges} of {on_flat}"
    );
}

#[test]
fn stone8_stays_off_ground_that_its_mesh_stands_clear_of() {
    let is_stone8 = |r: &&Rock| r.model.path.contains("stone8");
    let mut w = World::new(BELOW, SurfaceClass::Rock);
    let flat = w.stones(&[]);
    assert!(flat.iter().filter(is_stone8).count() > 100);
    w.set_terrain(|x, _| 200.0 + x * 30_f64.to_radians().tan());
    let steep = w.stones(&[]);
    let inside: Vec<&Rock> = steep
        .iter()
        .filter(|r| (10.0..1010.0).contains(&r.at.0))
        .collect();
    assert_eq!(inside.iter().filter(|r| is_stone8(r)).count(), 0);
    // another stone is drawn there
    assert!(
        steep.len() * 10 > flat.len() * 9,
        "{} {}",
        steep.len(),
        flat.len()
    );
}

/// How far the lowest edge point of the bottom stands above the ground, and how far the ground rises above the
/// ground plane of the author in the middle, as a share of what the rock shows on flat ground.
fn edges_and_middle(r: &Rock, hm: &Heightmap) -> (f64, f64) {
    let (lo, hi) = (r.model.shape.min, r.model.shape.max);
    let mix = |i: usize, t: f64| lo[i] + t * (hi[i] - lo[i]);
    let above = |p: [f64; 3]| {
        let q = world(&r.seat, r.at, r.yaw, r.scale, p);
        q[1] - hm.sample_game(q[0], q[2])
    };
    let steps = 0..=16;
    let hangs = steps
        .flat_map(|k| {
            let t = f64::from(k) / 16.0;
            [(t, 0.0), (t, 1.0), (0.0, t), (1.0, t)]
        })
        .map(|(x, z)| above([mix(0, x), lo[1], mix(2, z)]))
        .fold(f64::NEG_INFINITY, f64::max);
    let shown = (hi[1] - r.model.zero_sink_m) * r.scale;
    let rises = [
        (0.5, 0.5),
        (0.25, 0.25),
        (0.75, 0.25),
        (0.75, 0.75),
        (0.25, 0.75),
    ]
    .into_iter()
    .map(|(x, z)| -above([mix(0, x), 0.0, mix(2, z)]))
    .fold(f64::NEG_INFINITY, f64::max);
    // the zero of the design lies this deep already
    (hangs, (rises - r.model.zero_sink_m * r.scale) / shown)
}

#[test]
fn no_rock_on_a_sharp_step() {
    let mut w = World::new(ABOVE, SurfaceClass::Rock);
    w.project.rocks.density = 2.0;
    // banks of 1.4 m, one cell wide, every 16 m
    w.set_terrain(|x, _| 1600.0 + 1.4 * (x / 16.0).floor());
    let rocks: Vec<Rock> = w.stones(&[]).into_iter().chain(w.big()).collect();
    assert!(rocks.len() > 500, "{}", rocks.len());
    for r in rocks.iter().filter(|r| (20.0..1000.0).contains(&r.at.0)) {
        let (hangs, rises) = edges_and_middle(r, &w.heightmap);
        assert!(hangs <= 0.05 + 1e-6, "{hangs} {r:?}");
        assert!(rises <= 0.5 + 1e-6, "{rises} {r:?}");
    }
}

/// A ground area of the tags `tags` between the latitudes and longitudes.
fn area(tags: (&str, &str), south_west: (f64, f64), north_east: (f64, f64)) -> GroundArea {
    let (s, w, n, e) = (south_west.0, south_west.1, north_east.0, north_east.1);
    GroundArea {
        tags: std::iter::once((tags.0.to_owned(), tags.1.to_owned())).collect(),
        outer: vec![(s, w), (s, e), (n, e), (n, w), (s, w)],
        holes: Vec::new(),
    }
}

#[test]
fn natural_grass_counts_by_height_and_a_drawn_meadow_does_not() {
    let grass = |w: &World, areas: Vec<GroundArea>| {
        let land = OsmLand {
            ground: areas,
            ..OsmLand::default()
        };
        NaturalGrass::new(&w.project, &land, CELLS, CELL).expect("a mask")
    };
    let everywhere = |tags| area(tags, (47.0, 12.0), (48.0, 14.0));
    let at = (500.0, 500.0);
    for (height, ground) in [
        (ABOVE, Some(RockGround::HighGrass)),
        (BELT, Some(RockGround::Belt)),
        (BELOW, None),
    ] {
        let mut w = World::new(height, SurfaceClass::Meadow);
        w.grass = Some(grass(&w, vec![everywhere(("natural", "grassland"))]));
        assert_eq!(w.with(|i| ground_at(i, at)), ground, "{height}");
        // a meadow drawn inside the grassland is cultivated
        let meadow = area(("landuse", "meadow"), (47.549, 12.974), (47.551, 12.976));
        let natural = everywhere(("natural", "grassland"));
        w.grass = Some(grass(&w, vec![natural, meadow]));
        assert_eq!(w.with(|i| ground_at(i, (512.0, 512.0))), None, "{height}");
    }
    let w = World::new(ABOVE, SurfaceClass::Meadow);
    assert_eq!(w.with(|i| ground_at(i, at)), None, "without OpenStreetMap");
}

/// A grassland with another tag that says it is farmed or built on is no natural grass.
#[test]
fn a_farmed_or_settled_grassland_is_not_natural() {
    let mut w = World::new(ABOVE, SurfaceClass::Meadow);
    let mut found = |key: &str, value: &str| {
        let mut both = area(("natural", "grassland"), (47.0, 12.0), (48.0, 14.0));
        both.tags.insert(key.to_owned(), value.to_owned());
        let land = OsmLand {
            ground: vec![both],
            ..OsmLand::default()
        };
        w.grass = Some(NaturalGrass::new(&w.project, &land, CELLS, CELL).expect("a mask"));
        w.with(|i| ground_at(i, (500.0, 500.0)))
    };
    for (key, value) in [
        ("landuse", "meadow"),
        ("landuse", "village_green"),
        ("landuse", "farmland"),
        ("landuse", "pasture"),
        ("landuse", "orchard"),
        ("landuse", "vineyard"),
        ("landuse", "residential"),
        ("landuse", "farmyard"),
        ("landuse", "military"),
        ("landuse", "recreation_ground"),
        ("leisure", "golf_course"),
        ("grassland", "meadow"),
        ("grassland", "pasture"),
    ] {
        assert_eq!(found(key, value), None, "{key}={value}");
    }
    for (key, value) in [("landuse", "grass"), ("grassland", "alpine")] {
        let ground = found(key, value);
        assert_eq!(ground, Some(RockGround::HighGrass), "{key}={value}");
    }
}

/// The east and north borders of the map belong to the cells beside them, not to the start of the next row.
#[test]
fn the_natural_grass_at_the_border_is_that_of_the_edge_cell() {
    let mut w = World::new(ABOVE, SurfaceClass::Meadow);
    let mut found = |west: f64, east: f64, at: (f64, f64)| {
        let land = OsmLand {
            ground: vec![area(("natural", "grassland"), (47.0, west), (48.0, east))],
            ..OsmLand::default()
        };
        w.grass = Some(NaturalGrass::new(&w.project, &land, CELLS, CELL).expect("a mask"));
        w.with(|i| ground_at(i, at))
    };
    let map = f64::from(CELLS) * CELL;
    let high = Some(RockGround::HighGrass);
    // the west half only: the start of every row
    assert_eq!(found(12.0, 12.975, (1.0, 100.0)), high);
    assert_eq!(found(12.0, 12.975, (map, 100.0)), None);
    assert_eq!(found(12.0, 14.0, (map, map)), high);
}

/// The stones of a rebuild may lie a little elsewhere: a replaced one stays where the edit was made, which is where the
/// trees gave way.
#[test]
fn a_replaced_stone_stays_where_its_plants_were_cleared() {
    let (world, rocks) = open_rocks();
    let stone = &rocks[0];
    // followed by its id, and by its place under an id that no rock has
    for id in [stone.id.to_string(), "rock/stone:999:999/0".to_owned()] {
        let edit = PinnedEdit {
            generated_yaw: stone.yaw + 1.0,
            ..pinned(
                &id,
                stone.model.path,
                (stone.at.0 + 0.5, stone.at.1),
                Override::Replaced {
                    model: BIG_ROCK_MODELS[0].path.to_owned(),
                },
            )
        };
        let edits = [edit];
        let edited = apply_rock_edits(&rocks, &edits, &world.heightmap);
        assert_eq!(edited.orphans, [], "{id}");
        assert_eq!(edited.objects.objects.len(), rocks.len(), "{id}");
        let shapes = big_rock_shapes(&edited);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes, under_replaced_stones(&edits, &world.heightmap));
    }
}
