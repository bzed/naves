// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground class of every map cell.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use naves_core::heightmap::Heightmap;
use naves_core::surface::{
    SurfaceClass, SurfaceGrid, grass_limit_m, procedural_class, procedural_grid, surface_grid_size,
};

const LIMIT: f32 = 1000.0;

fn flat(size: u32, height: f32) -> Heightmap {
    Heightmap {
        size,
        cell_m: 4.0,
        h: vec![height; (size * size) as usize],
    }
}

#[test]
fn grid_size_is_capped() {
    assert_eq!(surface_grid_size(1024), 4096);
    assert_eq!(surface_grid_size(2048), 8192);
    assert_eq!(surface_grid_size(8192), 8192);
}

#[test]
fn slots_follow_the_mask_colours() {
    let slots: Vec<usize> = [
        SurfaceClass::Grass,
        SurfaceClass::Rock,
        SurfaceClass::Forest,
        SurfaceClass::Soil,
    ]
    .iter()
    .map(|c| c.slot())
    .collect();
    assert_eq!(slots, vec![0, 1, 2, 3]);
}

#[test]
fn at_clamps_to_the_map() {
    // 4 x 4 cells of 10 m; the class encodes the cell: column 0 grass, 1 rock, 2 forest, 3 soil
    let grid = SurfaceGrid::from_fn(4, 10.0, |col, _| match col {
        0 => SurfaceClass::Grass,
        1 => SurfaceClass::Rock,
        2 => SurfaceClass::Forest,
        _ => SurfaceClass::Soil,
    });
    assert_eq!(grid.at(5.0, 5.0), SurfaceClass::Grass);
    assert_eq!(grid.at(15.0, 5.0), SurfaceClass::Rock);
    assert_eq!(grid.at(-100.0, 5.0), SurfaceClass::Grass);
    assert_eq!(grid.at(1.0e6, 5.0), SurfaceClass::Soil);
    assert_eq!(grid.at(25.0, -50.0), SurfaceClass::Forest);
}

#[test]
fn from_fn_is_south_row_first() {
    let grid = SurfaceGrid::from_fn(2, 10.0, |_, row| {
        if row == 0 {
            SurfaceClass::Rock
        } else {
            SurfaceClass::Soil
        }
    });
    assert_eq!(grid.at(5.0, 5.0), SurfaceClass::Rock, "south");
    assert_eq!(grid.at(5.0, 15.0), SurfaceClass::Soil, "north");
}

#[test]
fn procedural_rule_is_unchanged() {
    // a 60 degree wall: height rises by tan(60) * 4 m per vertex along x from column 128 on
    let mut hm = flat(256, 0.0);
    for row in 0..256usize {
        for col in 128..256usize {
            hm.h[row * 256 + col] = ((col - 128) as f32) * 4.0 * 3.0_f32.sqrt();
        }
    }
    let grid = procedural_grid(&hm, LIMIT);
    assert_eq!(grid.size, 1024);
    assert_eq!(
        grid.at(80.0, 400.0),
        SurfaceClass::Grass,
        "flat below the limit"
    );
    assert_eq!(grid.at(900.0, 400.0), SurfaceClass::Rock, "on the wall");
    assert_eq!(
        procedural_grid(&flat(256, 1100.0), LIMIT).at(500.0, 500.0),
        SurfaceClass::Rock,
        "flat above the limit"
    );
    assert_eq!(
        procedural_grid(&flat(256, 900.0), LIMIT).at(500.0, 500.0),
        SurfaceClass::Grass
    );
}

#[test]
fn procedural_class_uses_slope_and_height() {
    use naves_core::heightmap::Sample;
    let sample = |height, dz_dx| Sample {
        height,
        dz_dx,
        dz_dy: 0.0,
    };
    assert_eq!(
        procedural_class(&sample(10.0, 0.0), LIMIT),
        SurfaceClass::Grass
    );
    assert_eq!(
        procedural_class(&sample(2000.0, 0.0), LIMIT),
        SurfaceClass::Rock
    );
    assert_eq!(
        procedural_class(&sample(10.0, 1.0), LIMIT),
        SurfaceClass::Rock
    );
}

#[test]
fn the_grass_limit_is_a_real_altitude() {
    // measured with ESA WorldCover around Berchtesgaden; map heights are real heights times scale.height
    assert!((grass_limit_m(1.0) - 2100.0).abs() < 1e-3);
    assert!((grass_limit_m(0.5) - 1050.0).abs() < 1e-3);
}

// ---- build_surfaces ----

use naves_core::heightmap::MapGeo;
use naves_core::landcover::LandCover;
use naves_core::osm::{LandPolygon, OsmLand};
use naves_core::project::Project;
use naves_core::projection::LocalProjection;
use naves_core::surface::{SurfaceSources, build_surfaces};

const LAT: f64 = 47.585;
const LON: f64 = 12.965;

/// 2000 m real extent at half scale: a 1000 m map of 256 vertices (3.9 m) with 1024 surface cells.
fn project() -> Project {
    let mut p = Project::new("t", LAT, LON, 2000.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.scale.height = 1.0;
    p
}

fn heightmap(f: impl Fn(f64, f64) -> f32) -> Heightmap {
    let size = 256_u32;
    let cell = 1000.0 / f64::from(size);
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            h.push(f(f64::from(col) * cell, f64::from(row) * cell));
        }
    }
    Heightmap {
        size,
        cell_m: cell as f32,
        h,
    }
}

/// Flat ground at 100 m: the rules say grass.
fn flat_map() -> Heightmap {
    heightmap(|_, _| 100.0)
}

/// A square polygon around the map position (`x`, `y`), `half` map metres to each side.
fn square_at(
    p: &Project,
    x: f64,
    y: f64,
    half: f64,
    class: SurfaceClass,
    priority: u8,
) -> LandPolygon {
    let geo = MapGeo::new(p).unwrap();
    let corner = |dx: f64, dy: f64| geo.to_geo(x + dx, y + dy).unwrap();
    LandPolygon {
        class,
        priority,
        outer: vec![
            corner(-half, -half),
            corner(half, -half),
            corner(half, half),
            corner(-half, half),
            corner(-half, -half),
        ],
        holes: Vec::new(),
    }
}

fn osm(polygons: Vec<LandPolygon>) -> OsmLand {
    OsmLand {
        polygons,
        lots: Vec::new(),
        skipped_rings: 0,
        skipped_lot_rings: 0,
    }
}

/// Land cover that says `code(lat, lon)` over a window that covers the whole map.
fn land_cover(code: impl Fn(f64, f64) -> u8) -> LandCover {
    LandCover::from_fn(LON - 0.05, LAT - 0.05, LON + 0.05, LAT + 0.05, 0.0001, code)
}

fn sources<'a>(lc: Option<&'a LandCover>, osm: Option<&'a OsmLand>) -> SurfaceSources<'a> {
    SurfaceSources {
        land_cover: lc,
        osm,
    }
}

#[test]
fn osm_beats_land_cover() {
    let p = project();
    let lc = land_cover(|_, _| 10); // forest everywhere
    let lake = osm(vec![square_at(
        &p,
        500.0,
        500.0,
        100.0,
        SurfaceClass::Soil,
        3,
    )]);
    let built = build_surfaces(&p, &flat_map(), &sources(Some(&lc), Some(&lake))).unwrap();
    assert_eq!(built.grid.at(500.0, 500.0), SurfaceClass::Soil);
    assert_eq!(built.grid.at(100.0, 100.0), SurfaceClass::Forest);
}

#[test]
fn higher_priority_polygon_wins() {
    let p = project();
    // overlapping squares: the big one is rock (priority 2), the small one built-up (priority 1), listed first
    let land = osm(vec![
        square_at(&p, 500.0, 500.0, 50.0, SurfaceClass::Soil, 1),
        square_at(&p, 500.0, 500.0, 200.0, SurfaceClass::Rock, 2),
    ]);
    let built = build_surfaces(&p, &flat_map(), &sources(None, Some(&land))).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Rock,
        "centre: both, rock wins"
    );
    assert_eq!(
        built.grid.at(500.0, 650.0),
        SurfaceClass::Rock,
        "only the big square"
    );
}

#[test]
fn a_hole_lets_the_land_cover_through() {
    let p = project();
    let mut lake = square_at(&p, 500.0, 500.0, 200.0, SurfaceClass::Soil, 3);
    lake.holes
        .push(square_at(&p, 500.0, 500.0, 50.0, SurfaceClass::Soil, 3).outer);
    let lc = land_cover(|_, _| 30); // grassland
    let land = osm(vec![lake]);
    let built = build_surfaces(&p, &flat_map(), &sources(Some(&lc), Some(&land))).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Grass,
        "the island"
    );
    assert_eq!(built.grid.at(500.0, 650.0), SurfaceClass::Soil, "the water");
}

#[test]
fn land_cover_beats_the_rules() {
    let p = project();
    // a 60 degree wall everywhere: the rules say rock, WorldCover says grassland
    let wall = heightmap(|x, _| (x * 3.0_f64.sqrt()) as f32);
    let lc = land_cover(|_, _| 30);
    let built = build_surfaces(&p, &wall, &sources(Some(&lc), None)).unwrap();
    assert_eq!(built.grid.at(500.0, 500.0), SurfaceClass::Grass);
    assert!(built.uncovered_share < 1e-9);
}

#[test]
fn without_any_source_it_is_the_procedural_grid() {
    let p = project();
    let wall = heightmap(|x, _| {
        if x < 500.0 {
            100.0
        } else {
            ((x - 500.0) * 3.0_f64.sqrt()) as f32 + 100.0
        }
    });
    let built = build_surfaces(&p, &wall, &sources(None, None)).unwrap();
    assert_eq!(
        built.grid,
        procedural_grid(&wall, grass_limit_m(p.scale.height))
    );
    assert!(
        built.uncovered_share.abs() < 1e-12,
        "nothing to be uncovered by"
    );
}

#[test]
fn uncovered_part_uses_the_rules_and_is_reported() {
    let p = project();
    // the land cover covers the western half of the map only (forest); the eastern half is high ground
    let geo = MapGeo::new(&p).unwrap();
    let (_, mid_lon) = geo.to_geo(500.0, 500.0).unwrap();
    let lc = LandCover::from_fn(
        LON - 0.05,
        LAT - 0.05,
        mid_lon,
        LAT + 0.05,
        0.0001,
        |_, _| 10,
    );
    let map = heightmap(|x, _| if x < 500.0 { 100.0 } else { 5000.0 });
    let built = build_surfaces(&p, &map, &sources(Some(&lc), None)).unwrap();
    assert_eq!(built.grid.at(250.0, 500.0), SurfaceClass::Forest, "covered");
    assert_eq!(
        built.grid.at(750.0, 500.0),
        SurfaceClass::Rock,
        "uncovered: the rules"
    );
    assert!(
        (built.uncovered_share - 0.5).abs() < 0.02,
        "share {}",
        built.uncovered_share
    );
}

#[test]
fn position_uses_the_map_scale() {
    // at scale.horizontal 0.5 a spot 500 real metres east of the centre is 250 map metres east of the map centre
    let p = project();
    let proj = LocalProjection::for_center(LAT, LON).unwrap();
    let (e, n) = proj.to_utm(LAT, LON).unwrap();
    let corner = |de: f64, dn: f64| proj.to_geo(e + 500.0 + de, n + dn).unwrap();
    let lake = LandPolygon {
        class: SurfaceClass::Soil,
        priority: 3,
        outer: vec![
            corner(-20.0, -20.0),
            corner(20.0, -20.0),
            corner(20.0, 20.0),
            corner(-20.0, 20.0),
            corner(-20.0, -20.0),
        ],
        holes: Vec::new(),
    };
    let land = osm(vec![lake]);
    let built = build_surfaces(&p, &flat_map(), &sources(None, Some(&land))).unwrap();
    assert_eq!(
        built.grid.at(750.0, 500.0),
        SurfaceClass::Soil,
        "250 m east of the map centre"
    );
    assert_eq!(built.grid.at(500.0, 500.0), SurfaceClass::Grass);
    assert_eq!(
        built.grid.at(990.0, 500.0),
        SurfaceClass::Grass,
        "where an unscaled position would land"
    );
}

#[test]
fn surfaces_are_deterministic() {
    let p = project();
    let lc = land_cover(|lat, lon| {
        if (lat * 1000.0 + lon * 1000.0) as i64 % 2 == 0 {
            10
        } else {
            40
        }
    });
    let land = osm(vec![
        square_at(&p, 300.0, 300.0, 80.0, SurfaceClass::Soil, 1),
        square_at(&p, 320.0, 320.0, 80.0, SurfaceClass::Rock, 2),
    ]);
    let a = build_surfaces(&p, &flat_map(), &sources(Some(&lc), Some(&land))).unwrap();
    let b = build_surfaces(&p, &flat_map(), &sources(Some(&lc), Some(&land))).unwrap();
    assert_eq!(a.grid, b.grid);
}

// --- strokes ------------------------------------------------------------------------------------------------------

mod stroke {
    use naves_core::surface::{SurfaceClass, SurfaceGrid};

    fn grass(size: u32, cell: f64) -> SurfaceGrid {
        SurfaceGrid::from_fn(size, cell, |_, _| SurfaceClass::Grass)
    }

    #[test]
    fn a_stroke_paints_its_width() {
        let mut g = grass(100, 10.0);
        g.stroke(&[(500.0, 100.0), (500.0, 900.0)], 30.0, SurfaceClass::Soil);
        // cell centres at 495 and 485 (15 m from the line) are inside, 475 (25 m) is not
        assert_eq!(g.at(495.0, 500.0), SurfaceClass::Soil);
        assert_eq!(g.at(505.0, 500.0), SurfaceClass::Soil);
        assert_eq!(g.at(484.0, 500.0), SurfaceClass::Soil);
        assert_eq!(g.at(474.0, 500.0), SurfaceClass::Grass);
        assert_eq!(g.at(530.0, 500.0), SurfaceClass::Grass);
        // not beyond its ends
        assert_eq!(g.at(500.0, 60.0), SurfaceClass::Grass);
    }

    #[test]
    fn a_stroke_paints_at_a_diagonal() {
        let mut g = grass(100, 10.0);
        g.stroke(&[(100.0, 100.0), (900.0, 900.0)], 30.0, SurfaceClass::Rock);
        assert_eq!(g.at(505.0, 495.0), SurfaceClass::Rock);
        assert_eq!(g.at(555.0, 445.0), SurfaceClass::Grass);
    }

    #[test]
    fn a_line_thinner_than_a_cell_still_leaves_a_trace() {
        let mut g = grass(100, 10.0);
        g.stroke(&[(500.0, 100.0), (500.0, 900.0)], 1.6, SurfaceClass::Soil);
        let painted = (0..100)
            .filter(|&row| {
                g.at(495.0, f64::from(row) * 10.0 + 5.0) == SurfaceClass::Soil
                    || g.at(505.0, f64::from(row) * 10.0 + 5.0) == SurfaceClass::Soil
            })
            .count();
        assert!(painted >= 75, "{painted}");
    }

    #[test]
    fn a_stroke_outside_the_map_is_clipped() {
        let mut g = grass(50, 10.0);
        g.stroke(&[(-300.0, 250.0), (900.0, 250.0)], 20.0, SurfaceClass::Soil);
        assert_eq!(g.at(5.0, 250.0), SurfaceClass::Soil);
        assert_eq!(g.at(495.0, 250.0), SurfaceClass::Soil);
        g.stroke(
            &[(-300.0, -300.0), (-100.0, -100.0)],
            20.0,
            SurfaceClass::Rock,
        );
        g.stroke(&[(1.0e9, 1.0e9), (2.0e9, 2.0e9)], 20.0, SurfaceClass::Rock);
        assert_eq!(g.at(5.0, 5.0), SurfaceClass::Grass);
    }

    #[test]
    fn an_empty_or_odd_line_does_nothing() {
        let mut g = grass(20, 10.0);
        let before = g.clone();
        g.stroke(&[], 10.0, SurfaceClass::Soil);
        g.stroke(&[(50.0, 50.0)], 10.0, SurfaceClass::Soil);
        g.stroke(&[(f64::NAN, 1.0), (5.0, 5.0)], 10.0, SurfaceClass::Soil);
        g.stroke(&[(0.0, 0.0), (100.0, 100.0)], f64::NAN, SurfaceClass::Soil);
        assert_eq!(g, before);
    }
}

mod fill_polygon {
    use naves_core::surface::{SurfaceClass, SurfaceGrid};

    type Ring = Vec<(f64, f64)>;

    fn grass(size: u32, cell: f64) -> SurfaceGrid {
        SurfaceGrid::from_fn(size, cell, |_, _| SurfaceClass::Grass)
    }

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
    }

    /// The cells of class `class`, counted at their centres.
    fn count(g: &SurfaceGrid, class: SurfaceClass) -> usize {
        let mut n = 0;
        for row in 0..g.size {
            for col in 0..g.size {
                let x = (f64::from(col) + 0.5) * g.cell_m;
                let y = (f64::from(row) + 0.5) * g.cell_m;
                if g.at(x, y) == class {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn tarmac_is_slot_four() {
        assert_eq!(SurfaceClass::Tarmac.slot(), 4);
        assert_eq!(SurfaceClass::Tarmac.name(), "Tarmac");
        assert_eq!(SurfaceClass::ALL.len(), 5);
        assert_eq!(SurfaceClass::ALL.get(4), Some(&SurfaceClass::Tarmac));
        // the average colour of the texture en_tarmac_old_ca: a dark, slightly blue grey
        assert_eq!(SurfaceClass::Tarmac.rgb(), [66, 68, 70]);
        let slots: Vec<usize> = SurfaceClass::ALL.iter().map(|c| c.slot()).collect();
        assert_eq!(slots, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_square_of_ten_metres_fills_a_hundred_cells() {
        let mut g = grass(40, 1.0);
        g.fill_polygon(&square(10.0, 10.0, 20.0, 20.0), &[], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 100);
        assert_eq!(g.at(10.5, 10.5), SurfaceClass::Tarmac);
        assert_eq!(g.at(19.5, 19.5), SurfaceClass::Tarmac);
        assert_eq!(g.at(20.5, 15.0), SurfaceClass::Grass);
        assert_eq!(g.at(9.5, 15.0), SurfaceClass::Grass);
    }

    #[test]
    fn a_hole_is_left_out() {
        let mut g = grass(40, 1.0);
        let hole = square(13.0, 13.0, 17.0, 17.0);
        g.fill_polygon(
            &square(10.0, 10.0, 20.0, 20.0),
            &[hole],
            SurfaceClass::Tarmac,
        );
        assert_eq!(count(&g, SurfaceClass::Tarmac), 84);
        assert_eq!(g.at(15.0, 15.0), SurfaceClass::Grass);
    }

    #[test]
    fn a_bow_tie_fills_both_triangles() {
        let mut g = grass(40, 1.0);
        let bow = vec![
            (10.0, 10.0),
            (30.0, 30.0),
            (30.0, 10.0),
            (10.0, 30.0),
            (10.0, 10.0),
        ];
        g.fill_polygon(&bow, &[], SurfaceClass::Tarmac);
        // the two triangles are left and right of the crossing in the middle
        assert_eq!(g.at(12.5, 20.5), SurfaceClass::Tarmac, "left triangle");
        assert_eq!(g.at(27.5, 20.5), SurfaceClass::Tarmac, "right triangle");
        assert_eq!(g.at(20.5, 12.5), SurfaceClass::Grass, "below the crossing");
        assert_eq!(g.at(20.5, 27.5), SurfaceClass::Grass, "above the crossing");
    }

    #[test]
    fn a_polygon_half_off_the_map_fills_only_the_cells_on_it() {
        let mut g = grass(20, 1.0);
        g.fill_polygon(&square(-10.0, 5.0, 10.0, 15.0), &[], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 100);
        let mut g = grass(20, 1.0);
        g.fill_polygon(&square(15.0, 15.0, 40.0, 40.0), &[], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 25);
    }

    #[test]
    fn a_polygon_that_is_not_a_number_fills_nothing() {
        let mut g = grass(20, 1.0);
        let mut ring = square(5.0, 5.0, 15.0, 15.0);
        ring[2].0 = f64::NAN;
        g.fill_polygon(&ring, &[], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 0);
        let mut hole = square(8.0, 8.0, 12.0, 12.0);
        hole[1].1 = f64::INFINITY;
        g.fill_polygon(&square(5.0, 5.0, 15.0, 15.0), &[hole], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 0);
        g.fill_polygon(&[], &[], SurfaceClass::Tarmac);
        g.fill_polygon(&[(1.0, 1.0), (2.0, 2.0)], &[], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 0);
    }

    #[test]
    fn a_hole_that_sticks_out_of_the_outer_ring_paints_nothing_outside_it() {
        let mut g = grass(40, 1.0);
        // the hole covers x 15..30, the outer ring only x 10..20
        let hole = square(15.0, 12.0, 30.0, 18.0);
        g.fill_polygon(
            &square(10.0, 10.0, 20.0, 20.0),
            &[hole],
            SurfaceClass::Tarmac,
        );
        assert_eq!(g.at(25.5, 15.5), SurfaceClass::Grass, "outside the lot");
        assert_eq!(g.at(17.5, 15.5), SurfaceClass::Grass, "in the hole");
        assert_eq!(g.at(12.5, 15.5), SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 100 - 5 * 6);
    }

    #[test]
    fn where_two_holes_overlap_nothing_is_painted() {
        let mut g = grass(40, 1.0);
        let one = square(12.0, 12.0, 18.0, 18.0);
        let two = square(15.0, 15.0, 24.0, 24.0);
        g.fill_polygon(
            &square(10.0, 10.0, 30.0, 30.0),
            &[one, two],
            SurfaceClass::Tarmac,
        );
        assert_eq!(g.at(16.5, 16.5), SurfaceClass::Grass, "in both holes");
        assert_eq!(g.at(13.5, 13.5), SurfaceClass::Grass, "in the first");
        assert_eq!(g.at(22.5, 22.5), SurfaceClass::Grass, "in the second");
        assert_eq!(g.at(11.5, 11.5), SurfaceClass::Tarmac);
        assert_eq!(g.at(27.5, 27.5), SurfaceClass::Tarmac);
        // 400 cells less the union of the holes: 36 + 81 - 9
        assert_eq!(count(&g, SurfaceClass::Tarmac), 400 - 108);
    }

    use naves_core::lot::{LotArea, LotKind, Placement, contains};
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    fn ring_of(points: &[(f64, f64)]) -> Ring {
        let mut ring = points.to_vec();
        ring.extend(points.first().copied());
        ring
    }

    proptest! {
        #![proptest_config(Config {
            cases: 256,
            rng_seed: RngSeed::Fixed(0x46_49_4C_4C),
            ..Config::default()
        })]

        /// The cells that are painted are those whose centre `lot::contains` says is inside: bow-ties, holes outside
        /// the ring and holes that overlap included.
        #[test]
        fn the_painted_cells_are_the_cells_that_the_lot_contains(
            outer in proptest::collection::vec((-10.0_f64..70.0, -10.0_f64..70.0), 3..9),
            holes in proptest::collection::vec(
                proptest::collection::vec((-10.0_f64..70.0, -10.0_f64..70.0), 3..7),
                0..4,
            ),
            cell in 0.6_f64..1.8,
        ) {
            let outer = ring_of(&outer);
            let holes: Vec<Ring> = holes.iter().map(|h| ring_of(h)).collect();
            let size = 64_u32;
            let mut g = grass(size, cell);
            g.fill_polygon(&outer, &holes, SurfaceClass::Tarmac);
            let area = LotArea {
                id: "osm/way/1".to_string(),
                kind: LotKind::CarPark,
                placement: Placement::Ground,
                outer,
                holes,
                area_m2: 0.0,
                surface_tag: None,
                holes_dropped: 0,
            };
            for row in 0..size {
                for col in 0..size {
                    let at = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
                    prop_assert_eq!(
                        g.at(at.0, at.1) == SurfaceClass::Tarmac,
                        contains(&area, at),
                        "cell ({}, {})", col, row
                    );
                }
            }
        }
    }

    #[test]
    fn cells_of_a_coarser_grid_are_taken_by_their_centre() {
        // 4 m cells: centres at 2, 6, 10, ...; the square 4..12 holds the centres 6 and 10 in each direction
        let mut g = grass(10, 4.0);
        g.fill_polygon(&square(4.0, 4.0, 12.0, 12.0), &[], SurfaceClass::Tarmac);
        assert_eq!(count(&g, SurfaceClass::Tarmac), 4);
    }
}

/// A polygon from map points (closed by the caller).
fn polygon_of(
    p: &Project,
    points: &[(f64, f64)],
    holes: &[Vec<(f64, f64)>],
    class: SurfaceClass,
    priority: u8,
) -> LandPolygon {
    let geo = MapGeo::new(p).unwrap();
    let ring = |r: &[(f64, f64)]| -> Vec<(f64, f64)> {
        r.iter().map(|&(x, y)| geo.to_geo(x, y).unwrap()).collect()
    };
    LandPolygon {
        class,
        priority,
        outer: ring(points),
        holes: holes.iter().map(|h| ring(h)).collect(),
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
}

#[test]
fn the_osm_layer_is_painted_as_before_the_shared_scanline() {
    // Guard written before the scanline was shared with `SurfaceGrid::fill_polygon`: land cover keeps its own
    // even-odd union of all rings (a hole that sticks out is painted, overlapping holes cancel).
    let p = project();
    let land = osm(vec![
        polygon_of(
            &p,
            &rect(100.0, 100.0, 400.0, 400.0),
            &[
                rect(150.0, 150.0, 250.0, 250.0),
                rect(200.0, 200.0, 300.0, 300.0),
                rect(380.0, 300.0, 460.0, 340.0),
            ],
            SurfaceClass::Soil,
            3,
        ),
        polygon_of(
            &p,
            &[
                (500.0, 100.0),
                (700.0, 300.0),
                (700.0, 100.0),
                (500.0, 300.0),
                (500.0, 100.0),
            ],
            &[],
            SurfaceClass::Rock,
            2,
        ),
        polygon_of(
            &p,
            &rect(900.0, 800.0, 1100.0, 1100.0),
            &[],
            SurfaceClass::Forest,
            1,
        ),
    ]);
    let lc = land_cover(|_, _| 30);
    let built = build_surfaces(&p, &flat_map(), &sources(Some(&lc), Some(&land))).unwrap();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for row in 0..built.grid.size {
        for col in 0..built.grid.size {
            let x = (f64::from(col) + 0.5) * built.grid.cell_m;
            let y = (f64::from(row) + 0.5) * built.grid.cell_m;
            hash ^= built.grid.at(x, y).slot() as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    assert_eq!(hash, 17_612_173_703_899_406_751);
}

#[test]
fn without_a_copy_the_surfaces_are_made_without_osm_and_the_error_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = project();
    p.sources.osm = vec!["osm/a.osm.pbf".into()];
    let wall = heightmap(|x, _| if x < 500.0 { 100.0 } else { 900.0 });
    let (grid, error) =
        naves_core::surface::project_surfaces_or_without_osm(&p, dir.path(), &wall).unwrap();
    assert!(
        matches!(error, Some(naves_core::osmcopy::CopyError::Missing)),
        "{error:?}"
    );
    // no OSM, no land cover: the default ground, not a failure
    assert_eq!(grid, procedural_grid(&wall, grass_limit_m(p.scale.height)));
    // the strict function still refuses
    assert!(naves_core::surface::project_surfaces(&p, dir.path(), &wall).is_err());
    // a project without OSM files has nothing to complain about
    p.sources.osm.clear();
    let (_, error) =
        naves_core::surface::project_surfaces_or_without_osm(&p, dir.path(), &wall).unwrap();
    assert!(error.is_none());
}
