// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where forest is, which trees, and the forest floor.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::climate::Climate;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::landcover::LandCover;
use naves_core::lot::{LotArea, LotKind, Placement};
use naves_core::osm::{LandPolygon, OsmLand, land_from};
use naves_core::project::Project;
use naves_core::surface::{
    SurfaceClass, SurfaceGrid, SurfaceSources, build_surfaces, osm_ground_polygons,
};
use naves_core::surround::{BuiltLine, LineKind, Surroundings};
use naves_core::vegetation::bands::{band_at, default_bands, project_bands};
use naves_core::vegetation::forest::{Forest, close_line_gaps, forest, paint_forest_floor};
use naves_core::vegetation::tags::Leaf;
use naves_formats::osm::{Node, OsmData, Way};

const LAT: f64 = 47.585;
const LON: f64 = 12.965;

/// 2000 m real at half scale: a 1000 m map, 1024 surface cells of about 0.98 m.
fn project() -> Project {
    let mut p = Project::new("t", LAT, LON, 2000.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.scale.height = 1.0;
    p
}

fn flat_map() -> Heightmap {
    Heightmap {
        size: 256,
        cell_m: 1000.0 / 256.0,
        h: vec![100.0; 256 * 256],
    }
}

/// `WorldCover` that says `code(x, y)` for the map position of every pixel.
fn cover(p: &Project, code: impl Fn(f64, f64) -> u8) -> LandCover {
    cover_px(p, 0.0001, code)
}

/// [`cover`] with pixels of `pixel_deg` degrees.
fn cover_px(p: &Project, pixel_deg: f64, code: impl Fn(f64, f64) -> u8) -> LandCover {
    let geo = MapGeo::new(p).unwrap();
    LandCover::from_fn(
        LON - 0.05,
        LAT - 0.05,
        LON + 0.05,
        LAT + 0.05,
        pixel_deg,
        |lat, lon| {
            let (x, y) = geo.to_map(lat, lon).unwrap();
            code(x, y)
        },
    )
}

fn inside(x: f64, y: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> bool {
    (x0..x1).contains(&x) && (y0..y1).contains(&y)
}

fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// OSM areas (way id, centre x, centre y, half side, tags), read as `land_from` reads them.
fn land_of(p: &Project, areas: &[Area<'_>]) -> OsmLand {
    let geo = MapGeo::new(p).unwrap();
    let mut data = OsmData::default();
    for &(id, x, y, half, pairs) in areas {
        let mut ids = Vec::new();
        for (i, (dx, dy)) in [(-half, -half), (half, -half), (half, half), (-half, half)]
            .into_iter()
            .enumerate()
        {
            let (lat, lon) = geo.to_geo(x + dx, y + dy).unwrap();
            let node = id * 10 + i64::try_from(i).unwrap();
            data.nodes.insert(
                node,
                Node {
                    id: node,
                    lat,
                    lon,
                    tags: BTreeMap::new(),
                },
            );
            ids.push(node);
        }
        ids.push(*ids.first().unwrap());
        data.ways.insert(
            id,
            Way {
                id,
                nodes: ids,
                tags: tags(pairs),
            },
        );
    }
    land_from(&data, geo.window(0.0).unwrap())
}

struct World {
    p: Project,
    hm: Heightmap,
    land: OsmLand,
    ground: Vec<(LandPolygon, SurfaceClass)>,
    cover: Option<LandCover>,
}

impl World {
    fn new(code: Option<&dyn Fn(f64, f64) -> u8>, areas: &[Area<'_>]) -> World {
        let p = project();
        let land = land_of(&p, areas);
        let ground = osm_ground_polygons(&land, Climate::Temperate);
        let cover = code.map(|c| cover(&p, c));
        World {
            p,
            hm: flat_map(),
            land,
            ground,
            cover,
        }
    }

    fn sources(&self) -> SurfaceSources<'_> {
        SurfaceSources {
            land_cover: self.cover.as_ref(),
            osm: Some(&self.land),
            osm_ground: &self.ground,
        }
    }

    fn surfaces(&self) -> SurfaceGrid {
        build_surfaces(&self.p, &self.hm, &self.sources())
            .unwrap()
            .grid
    }

    fn forest(&self) -> Forest {
        forest(&self.p, &self.hm, &self.sources(), &self.surfaces(), &[]).unwrap()
    }
}

/// An OSM area: way id, centre x and y, half side, tags.
type Area<'a> = (i64, f64, f64, f64, &'a [(&'a str, &'a str)]);

const FOREST_TAGS: &[(&str, &str)] = &[("landuse", "forest")];

#[test]
fn tree_cover_is_forest() {
    let w = World::new(
        Some(&|x, y| {
            if inside(x, y, 200.0, 600.0, 0.0, 1e4) {
                10
            } else {
                30
            }
        }),
        &[],
    );
    let f = w.forest();
    assert!(f.is_forest((400.0, 500.0)));
    assert!(!f.is_forest((800.0, 500.0)));
    assert!(f.share((400.0, 500.0)) > 0.99);
    assert!(f.share((800.0, 500.0)) < 0.01);
    // far from the edge, near it
    assert!(f.edge_distance_m((400.0, 500.0)) > 150.0);
    assert!(f.edge_distance_m((203.0, 500.0)) < 10.0);
    assert!(f.edge_distance_m((800.0, 500.0)) < 0.001);
    assert!(f.osm_leaf((400.0, 500.0)).is_none());
}

#[test]
fn small_clusters_become_groups() {
    // a forest block, and 8 x 8 m of trees (about 2 x 2 pixels, 0.03 ha real) far from it
    let w = World::new(
        Some(&|x, y| {
            if inside(x, y, 100.0, 500.0, 100.0, 500.0) || inside(x, y, 800.0, 808.0, 800.0, 808.0)
            {
                10
            } else {
                30
            }
        }),
        &[],
    );
    let f = w.forest();
    assert!(f.is_forest((300.0, 300.0)));
    assert!(!f.is_forest((804.0, 804.0)), "a group is no forest");
    let [g] = f.groups() else {
        panic!("one group, got {:?}", f.groups());
    };
    assert!((g.at.0 - 804.0).hypot(g.at.1 - 804.0) < 15.0, "{g:?}");
    assert!(g.area_m2 > 10.0 && g.area_m2 < 250.0, "{g:?}");
}

#[test]
fn small_holes_close() {
    let w = World::new(
        Some(&|x, y| {
            let hole = inside(x, y, 300.0, 308.0, 300.0, 308.0);
            let big = inside(x, y, 600.0, 660.0, 600.0, 660.0);
            if inside(x, y, 100.0, 900.0, 100.0, 900.0) && !hole && !big {
                10
            } else {
                30
            }
        }),
        &[],
    );
    let f = w.forest();
    assert!(f.is_forest((304.0, 304.0)), "the small hole closes");
    assert!(!f.is_forest((630.0, 630.0)), "a large clearing stays");
    assert_eq!(f.groups(), []);
}

#[test]
fn an_osm_meadow_cuts_a_clearing() {
    let w = World::new(
        Some(&|_, _| 10),
        &[(1, 500.0, 500.0, 50.0, &[("landuse", "meadow")])],
    );
    let f = w.forest();
    assert!(!f.is_forest((500.0, 500.0)));
    assert!(f.is_forest((800.0, 800.0)));
    assert!(f.is_forest((420.0, 500.0)), "outside the meadow");
}

#[test]
fn an_osm_forest_adds_forest_where_the_cover_has_none() {
    // cropland says nothing about trees
    let w = World::new(Some(&|_, _| 40), &[(1, 500.0, 500.0, 200.0, FOREST_TAGS)]);
    let f = w.forest();
    assert!(f.is_forest((500.0, 500.0)));
    assert!(!f.is_forest((100.0, 100.0)));
}

#[test]
fn a_large_open_area_inside_an_osm_forest_stays_open() {
    // grassland across x 400 to 600 (200 m x 800 m inside the forest) and a small patch of it at 200/200
    let w = World::new(
        Some(&|x, y| {
            if inside(x, y, 400.0, 600.0, 0.0, 1e4) || inside(x, y, 200.0, 208.0, 200.0, 208.0) {
                30
            } else {
                10
            }
        }),
        &[(1, 500.0, 500.0, 400.0, FOREST_TAGS)],
    );
    let f = w.forest();
    assert!(
        !f.is_forest((500.0, 500.0)),
        "the large clearing stays open"
    );
    assert!(f.is_forest((300.0, 500.0)));
    assert!(f.is_forest((204.0, 204.0)), "a small patch is forest again");
}

#[test]
fn without_land_cover_the_osm_areas_are_the_forest() {
    let w = World::new(None, &[(1, 500.0, 500.0, 100.0, FOREST_TAGS)]);
    let f = w.forest();
    assert!(f.is_forest((500.0, 500.0)));
    assert!(!f.is_forest((800.0, 800.0)));
    // no OSM at all, no land cover: no forest, no panic
    let none = SurfaceSources::default();
    let grid = w.surfaces();
    let f = forest(&w.p, &w.hm, &none, &grid, &[]).unwrap();
    assert!(!f.is_forest((500.0, 500.0)));
}

#[test]
fn the_share_is_smooth_across_the_edge() {
    let w = World::new(Some(&|x, _| if x < 500.0 { 10 } else { 30 }), &[]);
    let f = w.forest();
    let samples: Vec<f64> = (0..200)
        .map(|i| f.share((490.0 + f64::from(i) * 0.1, 500.0)))
        .collect();
    assert!(samples.windows(2).all(|w| w[1] <= w[0] + 1e-9), "monotone");
    assert!(
        samples.windows(2).all(|w| (w[0] - w[1]).abs() < 0.15),
        "no jump"
    );
    assert!(samples.iter().any(|v| (0.2..0.8).contains(v)));
    assert!(samples.first().unwrap() > &0.99 && samples.last().unwrap() < &0.01);
}

fn line(id: &str, original: &[(f64, f64)], built: Vec<Vec<(f64, f64)>>) -> BuiltLine {
    BuiltLine {
        id: id.to_string(),
        kind: LineKind::Path,
        original: original.to_vec(),
        built,
        half_width_m: 2.0,
    }
}

#[test]
fn forest_closes_over_a_line_that_left() {
    // forest everywhere, with three corridors of no trees that run from edge to edge
    let w = World::new(
        Some(&|x, y| {
            let corridor =
                (y - 300.0).abs() < 4.0 || (y - 700.0).abs() < 4.0 || (x - 800.0).abs() < 4.0;
            if corridor { 30 } else { 10 }
        }),
        &[],
    );
    let mut f = w.forest();
    assert!(!f.is_forest((200.0, 300.0)));
    assert!(!f.is_forest((200.0, 700.0)));
    assert!(!f.is_forest((800.0, 500.0)));
    let s = Surroundings {
        lines: vec![
            // dropped
            line("dropped", &[(0.0, 300.0), (1000.0, 300.0)], Vec::new()),
            // moved by 10 m
            line(
                "moved",
                &[(0.0, 700.0), (1000.0, 700.0)],
                vec![vec![(0.0, 710.0), (1000.0, 710.0)]],
            ),
            // moved by 2 m: stays
            line(
                "kept",
                &[(800.0, 0.0), (800.0, 1000.0)],
                vec![vec![(802.0, 0.0), (802.0, 1000.0)]],
            ),
        ],
        kept: Vec::new(),
    };
    let changed = close_line_gaps(&mut f, &s, 0.5);
    assert!(changed > 1000, "{changed}");
    assert!(f.is_forest((200.0, 300.0)), "the dropped path closes");
    assert!(f.is_forest((200.0, 700.0)), "the moved road closes");
    assert!(!f.is_forest((800.0, 500.0)), "2 m moved changes nothing");
    assert_eq!(close_line_gaps(&mut f, &Surroundings::default(), 0.5), 0);
}

#[test]
fn forest_does_not_close_over_an_osm_clearing() {
    let w = World::new(
        Some(&|_, _| 10),
        &[(1, 500.0, 500.0, 50.0, &[("landuse", "meadow")])],
    );
    let mut f = w.forest();
    let s = Surroundings {
        lines: vec![line("gone", &[(400.0, 500.0), (600.0, 500.0)], Vec::new())],
        kept: Vec::new(),
    };
    close_line_gaps(&mut f, &s, 0.5);
    assert!(!f.is_forest((500.0, 500.0)));
}

#[test]
fn bands_pick_by_real_height() {
    let bands = default_bands(Climate::Temperate);
    let below = |h: f64| band_at(&bands, h).map(|b| b.below_m);
    assert_eq!(below(0.0), Some(800.0));
    assert_eq!(below(799.9), Some(800.0));
    assert_eq!(below(800.0), Some(1400.0));
    assert_eq!(below(1500.0), Some(1800.0));
    assert_eq!(below(1900.0), Some(2000.0));
    assert_eq!(below(2000.0), None);
    assert_eq!(below(f64::NAN), None);
    let tree_line = band_at(&bands, 1900.0).unwrap();
    assert!((tree_line.density - 0.3).abs() < 1e-12);
    assert_eq!(tree_line.bushes.len(), 2);
    assert!((band_at(&bands, 100.0).unwrap().broadleaved - 0.6).abs() < 1e-12);
    let cold = default_bands(Climate::Cold);
    assert_eq!(band_at(&cold, 1199.0).unwrap().trees.len(), 2);
    assert!(band_at(&cold, 1200.0).is_none());
    let dry = default_bands(Climate::Dry);
    assert_eq!(band_at(&dry, 100.0).unwrap().trees[1].0, "olea");
}

#[test]
fn a_band_table_from_the_project_replaces_the_defaults() {
    let base = Project::new("t", LAT, LON, 2000.0);
    assert_eq!(project_bands(&base), default_bands(Climate::Temperate));
    let text = format!(
        "{}\n[[vegetation.band]]\nbelow_m = 500.0\nbroadleaved = 1.0\ntrees = {{ quercus = 3.0, fagus = 1.0 }}\n\n\
         [[vegetation.band]]\nbelow_m = 900.0\ntrees = {{ picea = 1.0 }}\nbushes = {{ betula = 1.0 }}\ndensity = 0.5\n",
        toml::to_string(&base).unwrap()
    );
    let p = Project::parse(&text).unwrap();
    let bands = project_bands(&p);
    assert_eq!(bands.len(), 2);
    assert_eq!(
        bands[0].trees,
        [("fagus".to_string(), 1.0), ("quercus".to_string(), 3.0)]
    );
    assert!((bands[1].density - 0.5).abs() < 1e-12);
    assert_eq!(band_at(&bands, 600.0).unwrap().below_m, 900.0);
    assert!(band_at(&bands, 1000.0).is_none());
    // the file round-trips, and a project without bands writes none
    assert_eq!(Project::parse(&toml::to_string(&p).unwrap()).unwrap(), p);
    assert!(!toml::to_string(&base).unwrap().contains("band"));
    // validation
    for bad in [
        "below_m = 900.0\n[[vegetation.band]]\nbelow_m = 500.0",
        "below_m = 500.0\nbroadleaved = 1.5",
        "below_m = 500.0\ndensity = -1.0",
        "below_m = 500.0\ntrees = { picea = -1.0 }",
        "below_m = 500.0\ntrees = { \"\" = 1.0 }",
        "below_m = nan",
    ] {
        let t = format!(
            "{}\n[[vegetation.band]]\n{bad}\n",
            toml::to_string(&base).unwrap()
        );
        assert!(Project::parse(&t).is_err(), "{bad}");
    }
}

#[test]
fn the_floor_follows_osm_then_the_band() {
    // forest everywhere; OSM says broadleaved at the west, needleleaved at the east, mixed in the south
    let w = World::new(
        Some(&|_, _| 10),
        &[
            (
                1,
                150.0,
                500.0,
                100.0,
                &[("landuse", "forest"), ("leaf_type", "broadleaved")],
            ),
            (
                2,
                850.0,
                500.0,
                100.0,
                &[("landuse", "forest"), ("leaf_type", "needleleaved")],
            ),
            (
                3,
                500.0,
                150.0,
                100.0,
                &[("landuse", "forest"), ("leaf_type", "mixed")],
            ),
        ],
    );
    let f = w.forest();
    assert_eq!(f.osm_leaf((150.0, 500.0)), Some(Leaf::Broadleaved));
    assert_eq!(f.osm_leaf((850.0, 500.0)), Some(Leaf::Needleleaved));
    assert_eq!(f.osm_leaf((500.0, 150.0)), None);
    assert_eq!(f.osm_leaf((500.0, 500.0)), None);

    let mut surfaces = w.surfaces();
    let edited = surfaces.cell_index(500, 500).unwrap();
    surfaces.set_class(edited, SurfaceClass::Rock);
    surfaces.mark_edited(edited);
    // 100 m real: the first default band, 60 % broadleaved
    let bands = default_bands(Climate::Temperate);
    let changed = paint_forest_floor(&mut surfaces, &f, &bands, &w.hm, &w.p.scale);
    assert!(changed > 0);
    assert_eq!(surfaces.at(150.0, 500.0), SurfaceClass::ForestDeciduous);
    assert_eq!(surfaces.at(850.0, 500.0), SurfaceClass::ForestConifer);
    assert_eq!(
        surfaces.at(500.0, 150.0),
        SurfaceClass::ForestDeciduous,
        "mixed: the band"
    );
    assert_eq!(
        surfaces.at(500.0, 700.0),
        SurfaceClass::ForestDeciduous,
        "no area: the band"
    );
    assert_eq!(
        surfaces.class_of(edited),
        Some(SurfaceClass::Rock),
        "edited cells stay"
    );

    // a band table with no broadleaved trees: only OSM's broadleaved area stays deciduous
    let mut bands = default_bands(Climate::Temperate);
    bands[0].broadleaved = 0.49;
    let mut surfaces = w.surfaces();
    paint_forest_floor(&mut surfaces, &f, &bands, &w.hm, &w.p.scale);
    assert_eq!(surfaces.at(150.0, 500.0), SurfaceClass::ForestDeciduous);
    assert_eq!(surfaces.at(500.0, 700.0), SurfaceClass::ForestConifer);
    // above the last band no trees speak: the conifer floor
    let mut surfaces = w.surfaces();
    paint_forest_floor(&mut surfaces, &f, &[], &w.hm, &w.p.scale);
    assert_eq!(surfaces.at(500.0, 700.0), SurfaceClass::ForestConifer);
    // the second run changes nothing
    assert_eq!(
        paint_forest_floor(&mut surfaces, &f, &[], &w.hm, &w.p.scale),
        0
    );
}

#[test]
fn a_tree_group_stands_on_grass() {
    let w = World::new(
        Some(&|x, y| {
            if inside(x, y, 100.0, 500.0, 100.0, 500.0) || inside(x, y, 800.0, 808.0, 800.0, 808.0)
            {
                10
            } else {
                30
            }
        }),
        &[],
    );
    let mut surfaces = w.surfaces();
    assert_eq!(
        surfaces.at(804.0, 804.0),
        SurfaceClass::ForestConifer,
        "the cover says forest"
    );
    let f = w.forest();
    assert_eq!(f.groups().len(), 1);
    paint_forest_floor(
        &mut surfaces,
        &f,
        &default_bands(Climate::Temperate),
        &w.hm,
        &w.p.scale,
    );
    assert_eq!(surfaces.at(804.0, 804.0), SurfaceClass::Grass);
    assert_eq!(surfaces.at(300.0, 300.0), SurfaceClass::ForestDeciduous);
}

#[test]
fn edge_distance_counts_to_the_nearest_clearing() {
    let f = Forest::from_fn(100, 1.0, |col, _| col >= 40);
    assert!((f.edge_distance_m((70.5, 50.5)) - 31.0).abs() < 1.5);
    assert!(f.edge_distance_m((10.5, 50.5)) < 0.001);
    assert!((f.edge_distance_m((40.5, 50.5)) - 1.0).abs() < 0.001);
    // the border of the map is no edge
    assert!(f.edge_distance_m((99.5, 99.5)) > 50.0);
}

fn unpaved_lot(x: f64, y: f64, half: f64) -> LotArea {
    LotArea {
        id: "osm/way/9".to_string(),
        kind: LotKind::CarPark,
        placement: Placement::Ground,
        outer: vec![
            (x - half, y - half),
            (x + half, y - half),
            (x + half, y + half),
            (x - half, y + half),
            (x - half, y - half),
        ],
        holes: Vec::new(),
        area_m2: 0.0,
        surface_tag: None,
        holes_dropped: 0,
    }
}

#[test]
fn a_dropped_line_along_a_forest_edge_closes_nothing() {
    // forest west of x = 490, open land east of it; the dropped line runs 10 m inside the open land, along the edge
    let w = World::new(Some(&|x, _| if x < 490.0 { 10 } else { 30 }), &[]);
    let mut f = w.forest();
    let s = Surroundings {
        lines: vec![line("edge", &[(500.0, 0.0), (500.0, 1000.0)], Vec::new())],
        kept: Vec::new(),
    };
    assert_eq!(close_line_gaps(&mut f, &s, 0.5), 0);
    assert!(!f.is_forest((496.0, 500.0)));
}

#[test]
fn an_unpaved_lot_inside_tree_cover_is_no_forest() {
    let w = World::new(Some(&|_, _| 10), &[]);
    let lot = unpaved_lot(500.0, 500.0, 30.0);
    let mut surfaces = w.surfaces();
    surfaces.fill_polygon(&lot.outer, &lot.holes, SurfaceClass::Grass);
    let f = forest(&w.p, &w.hm, &w.sources(), &surfaces, &[lot]).unwrap();
    assert!(!f.is_forest((500.0, 500.0)));
    assert!(f.is_forest((600.0, 500.0)));
    paint_forest_floor(
        &mut surfaces,
        &f,
        &default_bands(Climate::Temperate),
        &w.hm,
        &w.p.scale,
    );
    assert_eq!(
        surfaces.at(500.0, 500.0),
        SurfaceClass::Grass,
        "the lot's grass stays"
    );
    assert_eq!(surfaces.at(600.0, 500.0), SurfaceClass::ForestDeciduous);
}

#[test]
fn the_cluster_size_is_real_hectares_not_map_hectares() {
    // about 24 x 22 map m: 0.05 ha on the map but 0.2 ha real at half scale: forest, not a group
    let w = World::new(
        Some(&|x, y| {
            if inside(x, y, 400.0, 420.0, 400.0, 420.0) {
                10
            } else {
                30
            }
        }),
        &[],
    );
    let f = w.forest();
    assert!(f.is_forest((410.0, 410.0)));
    assert_eq!(f.groups(), []);
}

#[test]
fn a_group_inside_a_hole_that_closes_is_not_kept() {
    // a forest block with a small hole (two pixels) that holds a one-pixel clump of trees
    let mut w = World::new(None, &[]);
    // pixels of 1 to 2 map metres, so that a clump can lie inside a hole
    w.cover = Some(cover_px(&w.p, 0.00003, |x, y| {
        let hole = inside(x, y, 300.0, 306.0, 300.0, 306.0);
        let clump = inside(x, y, 302.0, 304.0, 302.0, 304.0);
        if inside(x, y, 100.0, 900.0, 100.0, 900.0) && (!hole || clump) {
            10
        } else {
            30
        }
    }));
    let f = w.forest();
    assert!(
        f.is_forest((303.0, 303.0)),
        "the hole closes over the clump"
    );
    assert!(f.is_forest((301.0, 305.0)), "and the rest of the hole");
    assert_eq!(f.groups(), [], "and the clump is no group");
}

#[test]
fn a_user_edit_to_a_non_forest_class_is_not_forest() {
    let world = World::new(Some(&|_, _| 10), &[]);
    let mut surfaces = world.surfaces();
    // the user painted a 40 x 40 m meadow
    for row in 480..520_u32 {
        for col in 480..520_u32 {
            let i = surfaces.cell_index(col, row).unwrap();
            surfaces.set_class(i, SurfaceClass::Meadow);
            surfaces.mark_edited(i);
        }
    }
    let mut trees = forest(&world.p, &world.hm, &world.sources(), &surfaces, &[]).unwrap();
    let at = (500.0, 500.0);
    assert!(!trees.is_forest(at));
    let gone = Surroundings {
        lines: vec![line("gone", &[(400.0, 500.0), (600.0, 500.0)], Vec::new())],
        kept: Vec::new(),
    };
    close_line_gaps(&mut trees, &gone, 0.5);
    assert!(!trees.is_forest(at), "it does not close back");
}

#[test]
fn bands_may_lie_at_or_below_sea_level() {
    let base = Project::new("t", LAT, LON, 2000.0);
    let t = format!(
        "{}\n[[vegetation.band]]\nbelow_m = -50.0\n[[vegetation.band]]\nbelow_m = 0.0\n[[vegetation.band]]\nbelow_m = 800.0\n",
        toml::to_string(&base).unwrap()
    );
    assert_eq!(project_bands(&Project::parse(&t).unwrap()).len(), 3);
}

#[test]
fn the_leaf_follows_leaf_type_or_wood_like_the_ground_class() {
    let w = World::new(
        Some(&|_, _| 10),
        &[
            (
                1,
                200.0,
                500.0,
                80.0,
                &[("landuse", "forest"), ("wood", "deciduous")],
            ),
            (
                2,
                500.0,
                500.0,
                80.0,
                &[("landuse", "forest"), ("wood", "coniferous")],
            ),
        ],
    );
    let f = w.forest();
    assert_eq!(f.osm_leaf((200.0, 500.0)), Some(Leaf::Broadleaved));
    assert_eq!(f.osm_leaf((500.0, 500.0)), Some(Leaf::Needleleaved));
}
