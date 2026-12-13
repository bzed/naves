// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground class of every map cell.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::climate::Climate;
use naves_core::heightmap::Heightmap;
use naves_core::surface::{
    GroundLimits, SurfaceClass, SurfaceGrid, edge_units, osm_ground_class, osm_ground_polygons,
    procedural_class, procedural_grid, surface_grid_size,
};

/// The procedural lines of these tests in map metres: bare ground above 1000 m, no snow.
const LIMITS: GroundLimits = GroundLimits {
    grass: 1000.0,
    snow: f32::INFINITY,
};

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
fn at_clamps_to_the_map() {
    // 4 x 4 cells of 10 m; the class encodes the cell: column 0 grass, 1 rock, 2 forest, 3 soil
    let grid = SurfaceGrid::from_fn(4, 10.0, |col, _| match col {
        0 => SurfaceClass::Grass,
        1 => SurfaceClass::Rock,
        2 => SurfaceClass::ForestConifer,
        _ => SurfaceClass::Soil,
    });
    assert_eq!(grid.at(5.0, 5.0), SurfaceClass::Grass);
    assert_eq!(grid.at(15.0, 5.0), SurfaceClass::Rock);
    assert_eq!(grid.at(-100.0, 5.0), SurfaceClass::Grass);
    assert_eq!(grid.at(1.0e6, 5.0), SurfaceClass::Soil);
    assert_eq!(grid.at(25.0, -50.0), SurfaceClass::ForestConifer);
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
    let grid = procedural_grid(&hm, LIMITS);
    assert_eq!(grid.size, 1024);
    assert_eq!(
        grid.at(80.0, 400.0),
        SurfaceClass::Grass,
        "flat below the limit"
    );
    assert_eq!(grid.at(900.0, 400.0), SurfaceClass::Rock, "on the wall");
    assert_eq!(
        procedural_grid(&flat(256, 1100.0), LIMITS).at(500.0, 500.0),
        SurfaceClass::Rock,
        "flat above the limit"
    );
    assert_eq!(
        procedural_grid(&flat(256, 900.0), LIMITS).at(500.0, 500.0),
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
        procedural_class(&sample(10.0, 0.0), LIMITS),
        SurfaceClass::Grass
    );
    assert_eq!(
        procedural_class(&sample(2000.0, 0.0), LIMITS),
        SurfaceClass::Rock
    );
    assert_eq!(
        procedural_class(&sample(10.0, 1.0), LIMITS),
        SurfaceClass::Rock
    );
}

#[test]
fn the_ground_lines_are_real_altitudes() {
    // measured with ESA WorldCover around Berchtesgaden; map heights are real heights times scale.height
    let mut p = Project::new("t", 47.585, 12.965, 2000.0);
    p.scale.height = 1.0;
    let limits = GroundLimits::of(&p);
    assert!(
        (limits.grass - 2100.0).abs() < 1e-3,
        "the default grass line"
    );
    assert!(
        (limits.snow - 2900.0).abs() < 1e-3,
        "the temperate snow line"
    );
    p.scale.height = 0.5;
    let limits = GroundLimits::of(&p);
    assert!((limits.grass - 1050.0).abs() < 1e-3);
    assert!((limits.snow - 1450.0).abs() < 1e-3);
}

// ---- build_surfaces ----

use naves_core::edits::{By, ClassSet, EdgeSet, GroundEdits, NewGroundArea};
use naves_core::heightmap::MapGeo;
use naves_core::landcover::LandCover;
use naves_core::osm::{LandPolygon, OsmLand, land_from};
use naves_core::project::Project;
use naves_core::projection::LocalProjection;
use naves_core::surface::{SurfaceSources, build_surfaces};
use naves_formats::osm::{Node, OsmData, Way};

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

/// [`procedural_grid`] with the edge width of `p`: the ground [`build_surfaces`] gives where no source decides a
/// cell, edges included.
fn procedural_with_edge(p: &Project, hm: &Heightmap) -> SurfaceGrid {
    let mut grid = procedural_grid(hm, GroundLimits::of(p));
    grid.fill_edge(edge_units(p.ground.edge_m));
    grid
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
        ..OsmLand::default()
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
        osm_ground: &[],
    }
}

/// The sources of a map whose ground areas come from OpenStreetMap alone.
fn ground_sources<'a>(
    lc: Option<&'a LandCover>,
    osm_ground: &'a [(LandPolygon, SurfaceClass)],
) -> SurfaceSources<'a> {
    SurfaceSources {
        land_cover: lc,
        osm: None,
        osm_ground,
    }
}

/// An OSM ground area (design 5.2): a square of `half` map metres and the class `osm_ground_class` decided for it.
fn ground_area(
    p: &Project,
    x: f64,
    y: f64,
    half: f64,
    class: SurfaceClass,
) -> (LandPolygon, SurfaceClass) {
    (square_at(p, x, y, half, class, 0), class)
}

/// The tags of an OSM element, as [`osm_ground_class`] takes them.
fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect()
}

/// An OSM way id, the map position of its centre, half its side in map metres and its tags.
type Area = (i64, f64, f64, f64, &'static [(&'static str, &'static str)]);

/// An OSM area of four nodes around the map position (`x`, `y`), `half` map metres to each side, closed.
fn area_way(
    p: &Project,
    id: i64,
    x: f64,
    y: f64,
    half: f64,
    pairs: &[(&str, &str)],
) -> (Vec<Node>, Way) {
    let geo = MapGeo::new(p).unwrap();
    let mut nodes = Vec::new();
    let mut ids = Vec::new();
    for (index, (dx, dy)) in [(-half, -half), (half, -half), (half, half), (-half, half)]
        .into_iter()
        .enumerate()
    {
        let (lat, lon) = geo.to_geo(x + dx, y + dy).unwrap();
        let node = id * 10 + i64::try_from(index).unwrap_or(0);
        nodes.push(Node {
            id: node,
            lat,
            lon,
            tags: BTreeMap::new(),
        });
        ids.push(node);
    }
    let first = ids.first().copied().unwrap_or_default();
    ids.push(first);
    (
        nodes,
        Way {
            id,
            nodes: ids,
            tags: tags(pairs),
        },
    )
}

/// The OSM areas of a map as [`land_from`] reads them: the ways and one data set in memory.
fn land_of_areas(p: &Project, areas: &[Area]) -> OsmLand {
    let mut data = OsmData::default();
    for &(id, x, y, half, pairs) in areas {
        let (nodes, way) = area_way(p, id, x, y, half, pairs);
        for node in nodes {
            data.nodes.insert(node.id, node);
        }
        data.ways.insert(way.id, way);
    }
    let window = MapGeo::new(p).unwrap().window(0.0).unwrap();
    land_from(&data, window)
}

/// The sources of a map whose OpenStreetMap data is read, projected and classified the way `LoadedSources` does it.
fn osm_sources<'a>(
    land: &'a OsmLand,
    ground: &'a [(LandPolygon, SurfaceClass)],
) -> SurfaceSources<'a> {
    SurfaceSources {
        land_cover: None,
        osm: Some(land),
        osm_ground: ground,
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
    assert_eq!(built.grid.at(100.0, 100.0), SurfaceClass::ForestConifer);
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
    assert_eq!(built.grid, procedural_with_edge(&p, &wall));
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
    let map = heightmap(|x, _| if x < 500.0 { 100.0 } else { 2500.0 });
    let built = build_surfaces(&p, &map, &sources(Some(&lc), None)).unwrap();
    assert_eq!(
        built.grid.at(250.0, 500.0),
        SurfaceClass::ForestConifer,
        "covered"
    );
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
    fn tarmac_is_the_fifth_class() {
        assert_eq!(SurfaceClass::Tarmac.name(), "Tarmac");
        assert_eq!(SurfaceClass::ALL.len(), 14);
        assert_eq!(SurfaceClass::ALL.get(4), Some(&SurfaceClass::Tarmac));
        // the average colour of the texture en_tarmac_old_ca: a dark, slightly blue grey
        assert_eq!(SurfaceClass::Tarmac.rgb(), [66, 68, 70]);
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
            SurfaceClass::ForestConifer,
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
            hash ^= class_index(built.grid.at(x, y));
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    assert_eq!(hash, 17_612_173_703_899_406_751);
}

// ---- the ground edits of edits/ground.toml -------------------------------------------------------------

#[test]
fn project_surfaces_apply_ground_edits() {
    let dir = tempfile::tempdir().unwrap();
    let p = project();
    let flat = flat_map();
    assert_eq!(
        naves_core::surface::project_surfaces(&p, dir.path(), &flat)
            .unwrap()
            .at(500.0, 500.0),
        SurfaceClass::Grass,
        "no file, no edits"
    );
    let geo = MapGeo::new(&p).unwrap();
    let corner = |dx: f64, dy: f64| geo.to_geo(500.0 + dx, 500.0 + dy).unwrap();
    let mut edits = GroundEdits::default();
    edits
        .add_area(NewGroundArea {
            ring: vec![
                corner(-50.0, -50.0),
                corner(50.0, -50.0),
                corner(50.0, 50.0),
                corner(-50.0, 50.0),
            ],
            class: Some(ClassSet::Class(SurfaceClass::Tarmac)),
            edge_m: Some(EdgeSet::Metres(0.0)),
            by: By::User,
        })
        .unwrap();
    edits.save(dir.path()).unwrap();
    let grid = naves_core::surface::project_surfaces(&p, dir.path(), &flat).unwrap();
    assert_eq!(grid.at(500.0, 500.0), SurfaceClass::Tarmac);
    assert_eq!(
        grid.at(100.0, 100.0),
        SurfaceClass::Grass,
        "outside the area"
    );
    let (col, row) = grid.cell_at(500.0, 500.0);
    let index = grid.cell_index(col, row).unwrap();
    assert_eq!(grid.edge_of(index), 0, "the edit's edge");
    // the view that goes on without OpenStreetMap applies them too
    let (without, error) =
        naves_core::surface::project_surfaces_or_without_osm(&p, dir.path(), &flat).unwrap();
    assert!(error.is_none());
    assert_eq!(without.at(500.0, 500.0), SurfaceClass::Tarmac);
    // a file that cannot be used is an error, not something to ignore
    std::fs::write(
        dir.path().join("edits/ground.toml"),
        "format = 1\n[[area]\nid = 1\n",
    )
    .unwrap();
    let err = naves_core::surface::project_surfaces(&p, dir.path(), &flat).unwrap_err();
    assert!(
        matches!(err, naves_core::surface::SurfaceError::Edits(_)),
        "{err}"
    );
    assert!(err.to_string().contains("edits/ground.toml"), "{err}");
    // the view that must not go blank shows the ground without the edits
    let (shown, error) =
        naves_core::surface::project_surfaces_or_without_osm(&p, dir.path(), &flat).unwrap();
    assert!(error.is_none());
    assert_ne!(
        shown.at(500.0, 500.0),
        SurfaceClass::Tarmac,
        "no edit shown"
    );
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
    assert_eq!(grid, procedural_with_edge(&p, &wall));
    // the strict function still refuses
    assert!(naves_core::surface::project_surfaces(&p, dir.path(), &wall).is_err());
    // a project without OSM files has nothing to complain about
    p.sources.osm.clear();
    let (_, error) =
        naves_core::surface::project_surfaces_or_without_osm(&p, dir.path(), &wall).unwrap();
    assert!(error.is_none());
}

// ---- the ground classes of design 5.2 --------------------------------------------------------------------------

#[test]
fn an_osm_meadow_over_worldcover_cropland_is_meadow() {
    let p = project();
    let lc = land_cover(|_, _| 40); // cropland everywhere: farmland
    let ground = [ground_area(&p, 500.0, 500.0, 100.0, SurfaceClass::Meadow)];
    let built = build_surfaces(&p, &flat_map(), &ground_sources(Some(&lc), &ground)).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Meadow,
        "the OSM meadow wins over the WorldCover cropland"
    );
    assert_eq!(built.grid.at(100.0, 100.0), SurfaceClass::Farmland);
}

#[test]
fn worldcover_snow_is_snow() {
    let p = project();
    let lc = land_cover(|_, _| 70); // snow and ice
    let built = build_surfaces(&p, &flat_map(), &sources(Some(&lc), None)).unwrap();
    assert_eq!(built.grid.at(500.0, 500.0), SurfaceClass::Snow);
}

#[test]
fn a_dry_climate_turns_worldcover_bare_into_sand() {
    let lc = land_cover(|_, _| 60); // bare and sparse vegetation
    let mut p = project();
    let temperate = build_surfaces(&p, &flat_map(), &sources(Some(&lc), None)).unwrap();
    assert_eq!(temperate.grid.at(500.0, 500.0), SurfaceClass::Rock);
    p.climate = Climate::Dry;
    let dry = build_surfaces(&p, &flat_map(), &sources(Some(&lc), None)).unwrap();
    assert_eq!(dry.grid.at(500.0, 500.0), SurfaceClass::Sand);
}

/// One case of the ground table: what the row is called, its tags and the class it has to give.
type GroundCase = (
    &'static str,
    &'static [(&'static str, &'static str)],
    Option<SurfaceClass>,
);

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one line per row of the design's table, which is the point of the test"
)]
fn every_row_of_the_osm_ground_table_has_its_class() {
    // one case per row of the OSM ground table of the design (5.2), with the tags the row names. The row decides in
    // the order of the table (snow, sand, rock, meadow, grass, scrub, farmland, orchard, forest, settlement), so a
    // case names one row only.
    let rows: &[GroundCase] = &[
        (
            "snow: a glacier",
            &[("natural", "glacier")],
            Some(SurfaceClass::Snow),
        ),
        (
            "sand: natural=sand",
            &[("natural", "sand")],
            Some(SurfaceClass::Sand),
        ),
        (
            "sand: a beach",
            &[("natural", "beach")],
            Some(SurfaceClass::Sand),
        ),
        (
            "sand: a desert",
            &[("natural", "desert")],
            Some(SurfaceClass::Sand),
        ),
        (
            "rock: bare rock",
            &[("natural", "bare_rock")],
            Some(SurfaceClass::Rock),
        ),
        (
            "rock: scree",
            &[("natural", "scree")],
            Some(SurfaceClass::Rock),
        ),
        (
            "rock: shingle",
            &[("natural", "shingle")],
            Some(SurfaceClass::Rock),
        ),
        (
            "rock: a quarry",
            &[("landuse", "quarry")],
            Some(SurfaceClass::Rock),
        ),
        (
            "meadow: landuse=meadow",
            &[("landuse", "meadow")],
            Some(SurfaceClass::Meadow),
        ),
        (
            "meadow: natural=grassland",
            &[("natural", "grassland")],
            Some(SurfaceClass::Meadow),
        ),
        (
            "meadow: a village green",
            &[("landuse", "village_green")],
            Some(SurfaceClass::Meadow),
        ),
        (
            "grass: landuse=grass",
            &[("landuse", "grass")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: a park",
            &[("leisure", "park")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: a garden",
            &[("leisure", "garden")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: a pitch",
            &[("leisure", "pitch")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: a golf course",
            &[("leisure", "golf_course")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: a cemetery",
            &[("landuse", "cemetery")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: a recreation ground",
            &[("landuse", "recreation_ground")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: allotments",
            &[("landuse", "allotments")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: heath",
            &[("natural", "heath")],
            Some(SurfaceClass::Grass),
        ),
        (
            "grass: fell",
            &[("natural", "fell")],
            Some(SurfaceClass::Grass),
        ),
        (
            "scrub ground",
            &[("natural", "scrub")],
            Some(SurfaceClass::Scrub),
        ),
        (
            "farmland",
            &[("landuse", "farmland")],
            Some(SurfaceClass::Farmland),
        ),
        (
            "orchard: an orchard",
            &[("landuse", "orchard")],
            Some(SurfaceClass::Orchard),
        ),
        (
            "orchard: a vineyard",
            &[("landuse", "vineyard")],
            Some(SurfaceClass::Orchard),
        ),
        (
            "forest floor: a forest without a leaf type",
            &[("landuse", "forest")],
            Some(SurfaceClass::ForestConifer),
        ),
        (
            "forest floor: a wood without a leaf type",
            &[("natural", "wood")],
            Some(SurfaceClass::ForestConifer),
        ),
        (
            "forest floor: leaf_type=broadleaved",
            &[("landuse", "forest"), ("leaf_type", "broadleaved")],
            Some(SurfaceClass::ForestDeciduous),
        ),
        (
            "forest floor: leaf_type=deciduous",
            &[("natural", "wood"), ("leaf_type", "deciduous")],
            Some(SurfaceClass::ForestDeciduous),
        ),
        (
            "forest floor: leaf_type=needleleaved",
            &[("landuse", "forest"), ("leaf_type", "needleleaved")],
            Some(SurfaceClass::ForestConifer),
        ),
        (
            "forest floor: leaf_type=mixed",
            &[("landuse", "forest"), ("leaf_type", "mixed")],
            Some(SurfaceClass::ForestConifer),
        ),
        (
            "forest floor: leaf_type=leafless",
            &[("landuse", "forest"), ("leaf_type", "leafless")],
            Some(SurfaceClass::ForestConifer),
        ),
        (
            "forest floor: the old wood=deciduous",
            &[("natural", "wood"), ("wood", "deciduous")],
            Some(SurfaceClass::ForestDeciduous),
        ),
        (
            "settlement: residential",
            &[("landuse", "residential")],
            Some(SurfaceClass::Settlement),
        ),
        (
            "settlement: commercial",
            &[("landuse", "commercial")],
            Some(SurfaceClass::Settlement),
        ),
        (
            "settlement: retail",
            &[("landuse", "retail")],
            Some(SurfaceClass::Settlement),
        ),
        (
            "settlement: industrial",
            &[("landuse", "industrial")],
            Some(SurfaceClass::Settlement),
        ),
        (
            "settlement: a farmyard",
            &[("landuse", "farmyard")],
            Some(SurfaceClass::Settlement),
        ),
        (
            "settlement: military",
            &[("landuse", "military")],
            Some(SurfaceClass::Settlement),
        ),
        // the table names `landuse=military`, not `military=*`: a danger area says nothing about the ground under it
        (
            "no ground: military=danger_area alone",
            &[("military", "danger_area")],
            None,
        ),
    ];
    for (what, pairs, want) in rows {
        let tags = tags(pairs);
        for climate in [Climate::Temperate, Climate::Cold, Climate::Dry] {
            assert_eq!(
                osm_ground_class(&tags, climate),
                *want,
                "{what} under the {} climate: {pairs:?}",
                climate.id()
            );
        }
    }
}

#[test]
fn allotments_are_grass() {
    let allotment = tags(&[("landuse", "allotments")]);
    assert_eq!(
        osm_ground_class(&allotment, Climate::Temperate),
        Some(SurfaceClass::Grass)
    );
}

#[test]
fn farmland_is_farmland() {
    assert_eq!(
        osm_ground_class(&tags(&[("landuse", "farmland")]), Climate::Temperate),
        Some(SurfaceClass::Farmland)
    );
    // the WorldCover cropland is farmland too
    let p = project();
    let lc = land_cover(|_, _| 40);
    let built = build_surfaces(&p, &flat_map(), &sources(Some(&lc), None)).unwrap();
    assert_eq!(built.grid.at(500.0, 500.0), SurfaceClass::Farmland);
}

#[test]
fn an_osm_forest_floor_follows_the_leaf_type() {
    for (leaf_type, class) in [
        ("broadleaved", SurfaceClass::ForestDeciduous),
        ("needleleaved", SurfaceClass::ForestConifer),
        ("mixed", SurfaceClass::ForestConifer),
        ("leafless", SurfaceClass::ForestConifer),
    ] {
        assert_eq!(
            osm_ground_class(
                &tags(&[("landuse", "forest"), ("leaf_type", leaf_type)]),
                Climate::Temperate
            ),
            Some(class),
            "leaf_type = {leaf_type}"
        );
    }
    // the old tag says the same
    assert_eq!(
        osm_ground_class(
            &tags(&[("natural", "wood"), ("wood", "deciduous")]),
            Climate::Temperate
        ),
        Some(SurfaceClass::ForestDeciduous)
    );
    assert_eq!(
        osm_ground_class(
            &tags(&[("natural", "wood"), ("wood", "coniferous")]),
            Climate::Temperate
        ),
        Some(SurfaceClass::ForestConifer)
    );
    assert_eq!(
        osm_ground_class(&tags(&[("natural", "wood")]), Climate::Temperate),
        Some(SurfaceClass::ForestConifer),
        "no leaf type: the conifer floor"
    );
}

#[test]
fn the_smallest_overlapping_area_wins() {
    let p = project();
    // a big meadow with a small scrub drawn inside it: the more specific drawing decides
    let ground = [
        ground_area(&p, 500.0, 500.0, 200.0, SurfaceClass::Meadow),
        ground_area(&p, 500.0, 500.0, 40.0, SurfaceClass::Scrub),
    ];
    let built = build_surfaces(&p, &flat_map(), &ground_sources(None, &ground)).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Scrub,
        "the smaller area"
    );
    assert_eq!(
        built.grid.at(500.0, 650.0),
        SurfaceClass::Meadow,
        "only the big one"
    );
}

#[test]
fn areas_of_the_same_size_are_decided_in_the_order_they_come_in() {
    // equal areas are decided by the order they were read in (ways and relations by id), never by timing
    let p = project();
    let scrub = ground_area(&p, 500.0, 500.0, 100.0, SurfaceClass::Scrub);
    let meadow = ground_area(&p, 500.0, 500.0, 100.0, SurfaceClass::Meadow);
    let first = build_surfaces(
        &p,
        &flat_map(),
        &ground_sources(None, &[scrub.clone(), meadow.clone()]),
    )
    .unwrap();
    let second = build_surfaces(&p, &flat_map(), &ground_sources(None, &[meadow, scrub])).unwrap();
    assert_eq!(first.grid.at(500.0, 500.0), SurfaceClass::Scrub);
    assert_eq!(second.grid.at(500.0, 500.0), SurfaceClass::Meadow);
}

#[test]
fn above_the_snow_line_is_snow() {
    let mut p = project();
    let high = heightmap(|_, _| 1200.0);
    p.ground.snow_line_m = Some(800.0);
    let snowed = build_surfaces(&p, &high, &sources(None, None)).unwrap();
    assert_eq!(snowed.grid.at(500.0, 500.0), SurfaceClass::Snow);
    // below the snow line the rock line decides, as before
    p.ground.snow_line_m = Some(1400.0);
    p.ground.grass_line_m = 900.0;
    let bare = build_surfaces(&p, &high, &sources(None, None)).unwrap();
    assert_eq!(
        bare.grid.at(500.0, 500.0),
        SurfaceClass::Rock,
        "above the grass line, below the snow line"
    );
}

#[test]
fn the_grass_line_setting_moves_the_rock_line() {
    let mut p = project();
    let high = heightmap(|_, _| 2200.0);
    let above = |p: &Project| {
        build_surfaces(p, &high, &sources(None, None))
            .unwrap()
            .grid
            .at(500.0, 500.0)
    };
    assert_eq!(above(&p), SurfaceClass::Rock, "above the default 2100 m");
    p.ground.grass_line_m = 2400.0;
    assert_eq!(above(&p), SurfaceClass::Grass, "below the new grass line");
}

// ---- above the snow line the land cover is snow ---------------------------------------------------------------

#[test]
fn bare_ground_of_the_land_cover_is_snow_above_the_line() {
    // WorldCover is summer data: the bare or sparse vegetation it calls a Watzmann summit (code 60) is snow above the
    // line, and the same bare ground below it stays rock
    let mut p = project();
    p.ground.snow_line_m = Some(800.0);
    let lc = land_cover(|_, _| 60);
    let at = |height| {
        build_surfaces(&p, &heightmap(|_, _| height), &sources(Some(&lc), None))
            .unwrap()
            .grid
            .at(500.0, 500.0)
    };
    assert_eq!(at(1200.0), SurfaceClass::Snow, "above the line");
    assert_eq!(
        at(600.0),
        SurfaceClass::Rock,
        "below it, in a temperate climate"
    );
}

#[test]
fn the_snow_line_takes_grass_and_moss_but_no_other_cover() {
    let mut p = project();
    p.ground.snow_line_m = Some(800.0);
    let high = heightmap(|_, _| 1200.0);
    let above = |code: u8| {
        let lc = land_cover(move |_, _| code);
        build_surfaces(&p, &high, &sources(Some(&lc), None))
            .unwrap()
            .grid
            .at(500.0, 500.0)
    };
    assert_eq!(above(30), SurfaceClass::Snow, "WorldCover grassland");
    assert_eq!(above(100), SurfaceClass::Snow, "WorldCover moss and lichen");
    assert_eq!(
        above(10),
        SurfaceClass::ForestConifer,
        "WorldCover tree cover keeps its floor"
    );
    assert_eq!(
        above(20),
        SurfaceClass::Scrub,
        "WorldCover shrubland stays shrubland"
    );
    assert_eq!(
        above(40),
        SurfaceClass::Farmland,
        "WorldCover cropland stays farmland"
    );
    assert_eq!(
        above(70),
        SurfaceClass::Snow,
        "WorldCover snow and ice, as it was before"
    );
}

#[test]
fn a_drawn_ground_area_above_the_line_keeps_its_class() {
    // OpenStreetMap is decided before the land cover, and the snow line does not override it
    let mut p = project();
    p.ground.snow_line_m = Some(800.0);
    let high = heightmap(|_, _| 1200.0);
    let lc = land_cover(|_, _| 60);
    let ground = [ground_area(&p, 500.0, 500.0, 100.0, SurfaceClass::Meadow)];
    let built = build_surfaces(&p, &high, &ground_sources(Some(&lc), &ground)).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Meadow,
        "the drawn meadow"
    );
    assert_eq!(
        built.grid.at(800.0, 500.0),
        SurfaceClass::Snow,
        "the land cover outside it"
    );
}

#[test]
fn a_drawn_rock_area_above_the_line_is_snow() {
    // OpenStreetMap draws alpine summits as `natural=bare_rock` or `scree`: above the line they are snow, below it rock
    let mut p = project();
    p.ground.snow_line_m = Some(800.0);
    let ground = [ground_area(&p, 500.0, 500.0, 100.0, SurfaceClass::Rock)];
    let at = |height| {
        build_surfaces(
            &p,
            &heightmap(|_, _| height),
            &ground_sources(None, &ground),
        )
        .unwrap()
        .grid
        .at(500.0, 500.0)
    };
    assert_eq!(at(1200.0), SurfaceClass::Snow, "above the line");
    assert_eq!(at(600.0), SurfaceClass::Rock, "below it");
}

#[test]
fn the_snow_line_above_the_land_cover_is_a_real_altitude() {
    // scale.height 0.5: a map height of 1300 m is 2600 m real, above a 2450 m line; 1200 m is 2400 m real
    let mut p = project();
    p.scale.height = 0.5;
    p.ground.snow_line_m = Some(2450.0);
    let lc = land_cover(|_, _| 60);
    let at = |height| {
        build_surfaces(&p, &heightmap(|_, _| height), &sources(Some(&lc), None))
            .unwrap()
            .grid
            .at(500.0, 500.0)
    };
    assert_eq!(at(1300.0), SurfaceClass::Snow, "2600 m real");
    assert_eq!(at(1200.0), SurfaceClass::Rock, "2400 m real");
}

/// [`SurfaceClass::ALL`] index of `class`: the number the golden grid is hashed with.
fn class_index(class: SurfaceClass) -> u64 {
    u64::try_from(
        SurfaceClass::ALL
            .iter()
            .position(|c| *c == class)
            .unwrap_or(0),
    )
    .unwrap_or(0)
}

/// An FNV-1a hash over the classes of a grid.
fn grid_hash(grid: &SurfaceGrid) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for row in 0..grid.size {
        for col in 0..grid.size {
            let x = (f64::from(col) + 0.5) * grid.cell_m;
            let y = (f64::from(row) + 0.5) * grid.cell_m;
            hash ^= class_index(grid.at(x, y));
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

#[test]
fn an_old_project_builds_the_pinned_ground() {
    // A project file of before the ground classes: it names neither a climate nor a `[ground]` table, so the
    // defaults decide. The grid is pinned by its hash, so any change to the ground classes, to the order of the
    // sources or to the rules shows up here.
    let p = Project::parse(&format!(
        "name = \"Pinned\"\n\
         world = \"pinned\"\n\
         \n\
         [area]\n\
         center_lat = {LAT}\n\
         center_lon = {LON}\n\
         real_extent_m = 2000.0\n\
         \n\
         [scale]\n\
         horizontal = 0.5\n\
         height = 1.0\n\
         \n\
         [grid]\n\
         terrain_size = 256\n\
         land_size = 32\n\
         \n\
         [sources]\n\
         dem = [\"dem/a.tif\"]\n"
    ))
    .unwrap();
    assert_eq!(p.climate, Climate::Temperate, "the default climate");
    // WorldCover over the western half only: cropland in the south, shrubland in the north
    let (mid_lat, mid_lon) = MapGeo::new(&p).unwrap().to_geo(500.0, 500.0).unwrap();
    let lc = LandCover::from_fn(
        LON - 0.05,
        LAT - 0.05,
        mid_lon,
        LAT + 0.05,
        0.0001,
        |lat, _| if lat > mid_lat { 20 } else { 40 },
    );
    // the rules: snow above the snow line, a 60 degree slope in the east
    let map = heightmap(|x, y| {
        if y > 700.0 {
            3000.0
        } else if x > 700.0 {
            (100.0 + (x - 700.0) * 3.0) as f32
        } else {
            100.0
        }
    });
    let water = osm(vec![square_at(
        &p,
        150.0,
        150.0,
        60.0,
        SurfaceClass::WaterBed,
        3,
    )]);
    let ground = [
        ground_area(&p, 350.0, 600.0, 80.0, SurfaceClass::Meadow),
        ground_area(&p, 700.0, 300.0, 50.0, SurfaceClass::ForestDeciduous),
    ];
    let sources = SurfaceSources {
        land_cover: Some(&lc),
        osm: Some(&water),
        osm_ground: &ground,
    };
    let built = build_surfaces(&p, &map, &sources).unwrap();
    let at = |x: f64, y: f64| built.grid.at(x, y);
    assert_eq!(at(100.0, 100.0), SurfaceClass::WaterBed, "the lake");
    assert_eq!(at(300.0, 200.0), SurfaceClass::Farmland, "WorldCover 40");
    assert_eq!(at(200.0, 600.0), SurfaceClass::Scrub, "WorldCover 20");
    assert_eq!(at(350.0, 600.0), SurfaceClass::Meadow, "the OSM meadow");
    assert_eq!(
        at(700.0, 300.0),
        SurfaceClass::ForestDeciduous,
        "the OSM broad-leaved wood"
    );
    assert_eq!(at(900.0, 300.0), SurfaceClass::Rock, "the wall");
    assert_eq!(at(600.0, 900.0), SurfaceClass::Snow, "above the snow line");
    assert_eq!(at(600.0, 100.0), SurfaceClass::Grass, "the fallback");
    assert!(
        (built.uncovered_share - 0.5).abs() < 0.02,
        "the eastern half has no land cover: {}",
        built.uncovered_share
    );
    assert_eq!(grid_hash(&built.grid), 17_157_774_938_929_598_457);
}

// ---- the OSM ground areas compete by size ----------------------------------------------------------------------

#[test]
fn a_park_inside_a_residential_area_is_grass() {
    // a village drawn as one area, with its park drawn on top of it: the smaller drawing decides, and a settlement is
    // no priority area
    let p = project();
    let land = land_of_areas(
        &p,
        &[
            (1, 500.0, 500.0, 200.0, &[("landuse", "residential")]),
            (2, 500.0, 500.0, 40.0, &[("leisure", "park")]),
        ],
    );
    let ground = osm_ground_polygons(&land, p.climate);
    let built = build_surfaces(&p, &flat_map(), &osm_sources(&land, &ground)).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Grass,
        "the park inside the village"
    );
    assert_eq!(
        built.grid.at(500.0, 650.0),
        SurfaceClass::Settlement,
        "the village around it"
    );
}

#[test]
fn a_forest_inside_a_military_area_is_a_forest_floor() {
    let p = project();
    let land = land_of_areas(
        &p,
        &[
            (1, 500.0, 500.0, 200.0, &[("landuse", "military")]),
            (2, 500.0, 500.0, 50.0, &[("landuse", "forest")]),
        ],
    );
    let ground = osm_ground_polygons(&land, p.climate);
    let built = build_surfaces(&p, &flat_map(), &osm_sources(&land, &ground)).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::ForestConifer,
        "the forest inside the training area"
    );
    assert_eq!(
        built.grid.at(500.0, 650.0),
        SurfaceClass::Settlement,
        "the training area around it"
    );
}

#[test]
fn sand_inside_scree_is_sand() {
    let p = project();
    let land = land_of_areas(
        &p,
        &[
            (1, 500.0, 500.0, 200.0, &[("natural", "scree")]),
            (2, 500.0, 500.0, 40.0, &[("natural", "sand")]),
        ],
    );
    let ground = osm_ground_polygons(&land, p.climate);
    let built = build_surfaces(&p, &flat_map(), &osm_sources(&land, &ground)).unwrap();
    assert_eq!(
        built.grid.at(500.0, 500.0),
        SurfaceClass::Sand,
        "the sand inside the scree"
    );
    assert_eq!(
        built.grid.at(500.0, 650.0),
        SurfaceClass::Rock,
        "the scree around it"
    );
}

#[test]
fn a_military_area_alone_is_not_ground() {
    // the table names `landuse=military` only: a danger area says nothing about the ground under it
    assert_eq!(
        osm_ground_class(&tags(&[("military", "danger_area")]), Climate::Temperate),
        None
    );
    assert_eq!(
        osm_ground_class(
            &tags(&[("military", "danger_area"), ("landuse", "forest")]),
            Climate::Temperate
        ),
        Some(SurfaceClass::ForestConifer),
        "the forest inside it is ground"
    );
    assert_eq!(
        osm_ground_class(&tags(&[("landuse", "military")]), Climate::Temperate),
        Some(SurfaceClass::Settlement)
    );
}

// --- the edge width and the edited bit per cell ------------------------------------------------------------------

mod edges {
    use naves_core::surface::{
        EDGE_STEP_M, RowSpan, SurfaceClass, SurfaceGrid, build_surfaces, edge_units,
    };

    use super::{flat_map, project, sources};

    /// A ring of map metres.
    type Ring = Vec<(f64, f64)>;

    /// A polygon: its outer ring and its holes.
    type Case = (Ring, Vec<Ring>);

    fn grass(size: u32, cell: f64) -> SurfaceGrid {
        SurfaceGrid::from_fn(size, cell, |_, _| SurfaceClass::Grass)
    }

    fn cells(grid: &SurfaceGrid) -> usize {
        usize::try_from(grid.size).unwrap().pow(2)
    }

    /// The cells the spans cover, as `(row, col)` pairs, and the check that no row says a cell twice.
    fn covered(spans: &[RowSpan]) -> Vec<(u32, u32)> {
        let mut last_row = None;
        let mut covered = Vec::new();
        for span in spans {
            assert!(span.from < span.to, "an empty span: {span:?}");
            if let Some((row, to)) = last_row {
                if row == span.row {
                    assert!(span.from >= to, "overlapping spans in row {row}: {span:?}");
                } else {
                    assert!(row < span.row, "rows out of order: {row} then {span:?}");
                }
            }
            last_row = Some((span.row, span.to));
            for col in span.from..span.to {
                covered.push((span.row, col));
            }
        }
        covered
    }

    /// The grid with `Soil` on every cell the spans cover.
    fn planned(grid: &SurfaceGrid, spans: &[RowSpan]) -> SurfaceGrid {
        let mut painted = grid.clone();
        for (row, col) in covered(spans) {
            if let Some(index) = painted.cell_index(col, row) {
                painted.set_class(index, SurfaceClass::Soil);
            }
        }
        painted
    }

    fn stroked(grid: &SurfaceGrid, line: &[(f64, f64)], width_m: f64) -> SurfaceGrid {
        let mut painted = grid.clone();
        painted.stroke(line, width_m, SurfaceClass::Soil);
        painted
    }

    fn filled(grid: &SurfaceGrid, outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>]) -> SurfaceGrid {
        let mut painted = grid.clone();
        painted.fill_polygon(outer, holes, SurfaceClass::Soil);
        painted
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
    }

    #[test]
    fn from_fn_grid_is_hard_and_unedited() {
        let grid = grass(4, 10.0);
        for index in 0..cells(&grid) {
            assert_eq!(grid.edge_of(index), 0, "cell {index}");
            assert!(!grid.is_edited(index), "cell {index}");
        }
        assert_eq!(grid.edge_of(16), 0, "past the last cell");
        assert!(!grid.is_edited(16), "past the last cell");
    }

    #[test]
    fn edge_units_rounds_and_clamps() {
        assert!((EDGE_STEP_M - 0.125).abs() < 1.0e-12);
        assert_eq!(edge_units(0.0), 0);
        assert_eq!(edge_units(0.125), 1);
        assert_eq!(edge_units(4.0), 32);
        assert_eq!(edge_units(31.875), 255, "the widest a u8 holds");
        assert_eq!(edge_units(32.0), 255, "the widest the setting allows");
        assert_eq!(edge_units(40.0), 255);
        assert_eq!(edge_units(f64::NAN), 0);
        assert_eq!(edge_units(-1.0), 0);
        assert_eq!(edge_units(0.06), 0, "less than half a step");
        assert_eq!(edge_units(0.0625), 1, "half a step rounds up");
    }

    #[test]
    fn build_surfaces_uses_project_edge() {
        let mut p = project();
        p.ground.edge_m = 2.5;
        let built = build_surfaces(&p, &flat_map(), &sources(None, None)).unwrap();
        let total = cells(&built.grid);
        assert!(total > 0);
        for index in 0..total {
            assert_eq!(built.grid.edge_of(index), 20, "cell {index}");
            assert!(!built.grid.is_edited(index), "cell {index}");
        }
    }

    #[test]
    fn a_cell_is_addressed_by_its_column_and_row() {
        // 4 x 4 cells of 10 m, the class encoding the column
        let mut grid = SurfaceGrid::from_fn(4, 10.0, |col, _| match col {
            0 => SurfaceClass::Grass,
            1 => SurfaceClass::Rock,
            2 => SurfaceClass::ForestConifer,
            _ => SurfaceClass::Soil,
        });
        assert_eq!(grid.cell_at(5.0, 5.0), (0, 0));
        assert_eq!(grid.cell_at(15.0, 25.0), (1, 2));
        assert_eq!(grid.cell_at(-100.0, 1.0e6), (0, 3), "clamped to the map");
        assert_eq!(grid.cell_index(2, 3), Some(14));
        assert_eq!(grid.cell_index(4, 0), None, "past the last column");
        assert_eq!(grid.cell_index(0, 4), None, "past the last row");
        assert_eq!(grid.class_of(14), Some(SurfaceClass::ForestConifer));
        assert_eq!(grid.class_of(16), None);
        grid.set_class(14, SurfaceClass::Tarmac);
        assert_eq!(grid.at(25.0, 35.0), SurfaceClass::Tarmac, "the same cell");
        grid.set_class(16, SurfaceClass::Tarmac); // past the grid: ignored
        assert_eq!(grid.class_of(16), None);
    }

    #[test]
    fn the_edge_is_set_per_cell_or_by_the_fill() {
        let mut grid = grass(4, 10.0);
        grid.fill_edge(32);
        for index in 0..cells(&grid) {
            assert_eq!(grid.edge_of(index), 32, "cell {index}");
        }
        grid.set_edge(5, 7);
        assert_eq!(grid.edge_of(5), 7);
        assert_eq!(grid.edge_of(4), 32, "the cell before it");
        grid.set_edge(16, 1); // past the grid: ignored
        assert_eq!(grid.edge_of(16), 0, "past the last cell");
    }

    #[test]
    fn edited_bits_set_and_clear_one_cell() {
        // 65 cells a side: the last word of the bitset is not full
        let mut grid = grass(65, 1.0);
        let last = cells(&grid) - 1;
        assert!(!grid.is_edited(0));
        grid.mark_edited(0);
        assert!(grid.is_edited(0));
        assert!(!grid.is_edited(1), "one cell only");
        assert!(!grid.is_edited(63), "the word boundary");
        grid.mark_edited(64);
        grid.mark_edited(last);
        assert!(grid.is_edited(64));
        assert!(grid.is_edited(last));
        assert!(!grid.is_edited(last - 1));
        grid.clear_edited(0);
        assert!(!grid.is_edited(0));
        assert!(grid.is_edited(64), "clearing one leaves the others");
        // out of range: ignored
        grid.mark_edited(last + 1);
        grid.mark_edited(usize::MAX);
        assert!(!grid.is_edited(last + 1));
        grid.clear_edited(last + 1);
        grid.clear_edited(usize::MAX);
        let before = grid.clone();
        grid.clear_edited(1);
        assert_eq!(
            grid, before,
            "clearing a bit that is not set changes nothing"
        );
    }

    #[test]
    fn two_grids_differ_by_their_edges_and_their_bits() {
        let grid = grass(8, 10.0);
        let mut wider = grid.clone();
        wider.set_edge(9, 4);
        assert_ne!(grid, wider, "the edges are compared");
        let mut marked = grid.clone();
        marked.mark_edited(9);
        assert_ne!(grid, marked, "the bits are compared");
        let mut same = grid.clone();
        same.set_edge(9, 0);
        same.mark_edited(9);
        same.clear_edited(9);
        assert_eq!(grid, same, "and nothing else");
    }

    #[test]
    fn stroke_spans_match_stroke() {
        let grid = grass(100, 10.0);
        let lines: [(&[(f64, f64)], f64); 8] = [
            // a vertical line
            (&[(500.0, 100.0), (500.0, 900.0)], 30.0),
            // a diagonal
            (&[(100.0, 100.0), (900.0, 900.0)], 30.0),
            // thinner than a cell
            (&[(500.0, 100.0), (500.0, 900.0)], 1.6),
            // two segments that meet at a right angle
            (&[(100.0, 500.0), (500.0, 500.0), (500.0, 900.0)], 20.0),
            // a line that crosses itself, so two segments cover the same cells
            (
                &[
                    (100.0, 100.0),
                    (900.0, 900.0),
                    (900.0, 100.0),
                    (100.0, 900.0),
                ],
                20.0,
            ),
            // off the map at both ends
            (&[(-300.0, 250.0), (1300.0, 250.0)], 20.0),
            // wholly off the map
            (&[(-300.0, -300.0), (-100.0, -100.0)], 20.0),
            // a repeated vertex: no length, but its cells
            (&[(505.0, 505.0), (505.0, 505.0), (505.0, 305.0)], 20.0),
        ];
        for (line, width_m) in lines {
            let spans = grid.stroke_spans(line, width_m);
            assert_eq!(
                planned(&grid, &spans),
                stroked(&grid, line, width_m),
                "{line:?} at {width_m} m"
            );
        }
    }

    #[test]
    fn stroke_spans_of_an_odd_line_are_empty() {
        let grid = grass(20, 10.0);
        let nothing = Vec::<RowSpan>::new();
        assert_eq!(grid.stroke_spans(&[], 10.0), nothing, "no line");
        assert_eq!(
            grid.stroke_spans(&[(50.0, 50.0)], 10.0),
            nothing,
            "one point"
        );
        assert_eq!(
            grid.stroke_spans(&[(f64::NAN, 1.0), (5.0, 5.0)], 10.0),
            nothing,
            "a point that is not a number"
        );
        assert_eq!(
            grid.stroke_spans(&[(0.0, 0.0), (100.0, 100.0)], f64::NAN),
            nothing,
            "a width that is not a number"
        );
    }

    #[test]
    fn a_hard_stroke_paints_and_hardens() {
        let line = [(500.0, 100.0), (500.0, 900.0)];
        let mut grid = grass(100, 10.0);
        grid.fill_edge(32);
        let spans = grid.stroke_spans(&line, 30.0);
        let painted = covered(&spans);
        assert_ne!(painted, Vec::new(), "the stroke covers something");
        grid.stroke_hard(&line, 30.0, SurfaceClass::Soil);
        let mut expected = grass(100, 10.0);
        expected.fill_edge(32);
        for (row, col) in painted {
            let index = expected.cell_index(col, row).unwrap();
            expected.set_class(index, SurfaceClass::Soil);
            expected.set_edge(index, 0);
        }
        assert_eq!(grid, expected);
    }

    #[test]
    fn a_hard_stroke_clears_the_edited_mark_of_the_cells_it_paints() {
        let line = [(500.0, 100.0), (500.0, 900.0)];
        let mut grid = grass(100, 10.0);
        let painted = covered(&grid.stroke_spans(&line, 30.0));
        let inside = grid.cell_index(painted[0].1, painted[0].0).unwrap();
        let outside = grid.cell_index(0, 0).unwrap();
        grid.mark_edited(inside);
        grid.mark_edited(outside);
        grid.stroke_hard(&line, 30.0, SurfaceClass::Soil);
        assert!(!grid.is_edited(inside), "a road bed is not an edit");
        assert!(
            grid.is_edited(outside),
            "cells off the stroke keep the mark"
        );
    }

    #[test]
    fn polygon_spans_match_fill_polygon() {
        let grid = grass(100, 10.0);
        let cases: [Case; 7] = [
            (rect(100.0, 100.0, 300.0, 300.0), Vec::new()),
            // with a hole
            (
                rect(100.0, 100.0, 300.0, 300.0),
                vec![rect(150.0, 150.0, 250.0, 250.0)],
            ),
            // a ring that crosses itself
            (
                vec![
                    (100.0, 100.0),
                    (300.0, 300.0),
                    (300.0, 100.0),
                    (100.0, 300.0),
                    (100.0, 100.0),
                ],
                Vec::new(),
            ),
            // half off the map
            (rect(-200.0, 100.0, 200.0, 300.0), Vec::new()),
            // wholly off the map
            (rect(-500.0, -500.0, -100.0, -100.0), Vec::new()),
            // two holes that overlap
            (
                rect(50.0, 50.0, 450.0, 450.0),
                vec![
                    rect(100.0, 100.0, 200.0, 200.0),
                    rect(150.0, 150.0, 250.0, 250.0),
                ],
            ),
            // no outer ring at all, only a hole
            (Vec::new(), vec![rect(1.0, 1.0, 2.0, 2.0)]),
        ];
        for (outer, holes) in cases {
            let spans = grid.polygon_spans(&outer, &holes);
            assert_eq!(
                planned(&grid, &spans),
                filled(&grid, &outer, &holes),
                "{outer:?} with {holes:?}"
            );
        }
        assert!(
            grid.polygon_spans(&[(f64::NAN, 1.0), (5.0, 5.0)], &[])
                .is_empty(),
            "a ring that is not a number fills nothing"
        );
    }
}
