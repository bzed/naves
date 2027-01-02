// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where forest is, which trees, and the forest floor.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::climate::Climate;
use naves_core::fill::Form;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::landcover::LandCover;
use naves_core::lot::{LotArea, LotKind, Placement};
use naves_core::objects::{GeneratedObject, ObjectId};
use naves_core::osm::{LandPolygon, OsmLand, land_from};
use naves_core::power::lines::power_lines;
use naves_core::power::poles::{PoleGround, place_poles};
use naves_core::project::{BandSetting, FillForm, FillSetting, Project};
use naves_core::surface::{
    SurfaceClass, SurfaceGrid, SurfaceSources, build_surfaces, osm_ground_polygons,
};
use naves_core::surround::{
    BuiltLine, ExclusionMask, KeepKind, KeptShape, LineKind, Outline, Surroundings,
    osm_surroundings, power_surroundings,
};
use naves_core::vegetation::bands::{
    Band, TreeLineProfile, Wander, band_at, default_bands, effective_height_m, in_dense_stand,
    in_dwarf_patch, in_edge_clump, project_bands,
};
use naves_core::vegetation::fills::{
    ModelCache, PRESET_IDS, VegetationInput, choose_model, choose_model_with, edge_real_m,
    place_fills, presets, project_presets, share_at, vegetation_fills,
};
use naves_core::vegetation::floor::{FloorInput, conifer_shares, paint_forest_floor};
use naves_core::vegetation::forest::{Forest, Wood, close_line_gaps, forest, osm_species};
use naves_core::vegetation::stands::{Age, stand_at};
use naves_core::vegetation::tags::{Kind as ModelKind, Leaf, SHIPPED_TAGS, TreeTags, read_tags};
use naves_formats::osm::{Node, OsmData, Way};

#[path = "common/veg.rs"]
mod veg;

use veg::{
    LAT, LON, Veg, cover, cover_px, covered_ground, crown_of, flat_sized, mugo, plain, project,
};

fn flat_map() -> Heightmap {
    Heightmap {
        size: 256,
        cell_m: 1000.0 / 256.0,
        h: vec![100.0; 256 * 256],
    }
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

/// Paints the forest floor of `w` with the shipped tags and these bands.
fn world_floor(surfaces: &mut SurfaceGrid, w: &World, f: &Forest, bands: &[Band]) -> usize {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    paint_forest_floor(
        surfaces,
        &FloorInput {
            project: &w.p,
            forest: f,
            bands,
            heightmap: &w.hm,
            tags: &tags,
            named_tags: &tags,
        },
    )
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
        unpaved: false,
        main: false,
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
    assert_eq!(below(2000.0), Some(2300.0), "the dwarf-pine belt");
    assert_eq!(below(2300.0), None);
    assert_eq!(below(f64::NAN), None);
    let tree_line = band_at(&bands, 1900.0).unwrap();
    // the thinning towards the tree line is the code's (design 9.5), not the band's
    assert!((tree_line.density - 1.0).abs() < 1e-12);
    assert_eq!(tree_line.bushes.len(), 2);
    assert!((band_at(&bands, 100.0).unwrap().broadleaved - 0.6).abs() < 1e-12);
    let cold = default_bands(Climate::Cold);
    assert_eq!(band_at(&cold, 1199.0).unwrap().trees.len(), 2);
    // the boreal belt of dwarf birch and low spruce, 150 m deep (design 9.6)
    let cold_belt = band_at(&cold, 1200.0).unwrap();
    assert!((cold_belt.below_m - 1350.0).abs() < 1e-9);
    assert_eq!(cold_belt.trees.len(), 0);
    assert!(band_at(&cold, 1350.0).is_none());
    let dry = default_bands(Climate::Dry);
    assert_eq!(band_at(&dry, 100.0).unwrap().trees[1].0, "olea");
    // the dry belt of scrub, 200 m deep
    let dry_belt = band_at(&dry, 1500.0).unwrap();
    assert!((dry_belt.below_m - 1700.0).abs() < 1e-9);
    assert_eq!(dry_belt.trees.len(), 0);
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
    // forest everywhere; OSM says broadleaved at the west, needleleaved at the east, mixed in the south. A [[fill]]
    // of the forest has no stands, so that the band rule is what is left after OSM (design 9.9: else the stand)
    let mut w = World::new(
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
    w.p.fills.push(override_fill("forest", 4.5, 250.0));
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
    let changed = world_floor(&mut surfaces, &w, &f, &bands);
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
    world_floor(&mut surfaces, &w, &f, &bands);
    assert_eq!(surfaces.at(150.0, 500.0), SurfaceClass::ForestDeciduous);
    assert_eq!(surfaces.at(500.0, 700.0), SurfaceClass::ForestConifer);
    // above the last band no trees speak: the conifer floor
    let mut surfaces = w.surfaces();
    world_floor(&mut surfaces, &w, &f, &[]);
    assert_eq!(surfaces.at(500.0, 700.0), SurfaceClass::ForestConifer);
    // the second run changes nothing
    assert_eq!(world_floor(&mut surfaces, &w, &f, &[]), 0);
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
    world_floor(&mut surfaces, &w, &f, &default_bands(Climate::Temperate));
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

#[test]
fn a_wood_knows_its_area_and_its_first_cell() {
    // a 100 x 100 m block and a 20 x 20 m one on a map of 400 m, cells of 1 m
    let f = Forest::from_fn(400, 1.0, |col, row| {
        ((10..110).contains(&col) && (10..110).contains(&row))
            || ((200..220).contains(&col) && (50..70).contains(&row))
    });
    let a = f.wood((60.5, 60.5)).unwrap();
    let b = f.wood((210.5, 60.5)).unwrap();
    assert!((a.area_m2 - 10_000.0).abs() < 500.0, "{a:?}");
    assert!((b.area_m2 - 400.0).abs() < 20.0, "{b:?}");
    assert_eq!(a.first_cell, (10, 10));
    assert_eq!(b.first_cell, (200, 50));
    assert_ne!(a, b);
    // a place just outside has the wood of the nearest forest
    let near: Option<Wood> = f.wood((115.5, 60.5));
    assert_eq!(near, Some(a));
    // far outside: the distance is capped
    assert_eq!(f.wood((395.5, 395.5)), None);
}

#[test]
fn woods_joined_by_a_closed_line_gap_are_one() {
    let w = World::new(
        Some(&|_, y| if (y - 500.0).abs() < 4.0 { 30 } else { 10 }),
        &[],
    );
    let mut f = w.forest();
    let north = f.wood((200.0, 700.0)).unwrap();
    let south = f.wood((200.0, 300.0)).unwrap();
    assert_ne!(north, south, "the corridor splits the forest");
    let s = Surroundings {
        lines: vec![line("gone", &[(0.0, 500.0), (1000.0, 500.0)], Vec::new())],
        kept: Vec::new(),
    };
    assert!(close_line_gaps(&mut f, &s, 0.5) > 0);
    assert_eq!(f.wood((200.0, 700.0)), f.wood((200.0, 300.0)));
    assert!(f.wood((200.0, 700.0)).unwrap().area_m2 > north.area_m2 + south.area_m2);
    // the signed distance follows: the corridor is inside now
    assert!(f.signed_edge_m((200.0, 500.0)) > 10.0);
}

const NONE: [&str; 0] = [];

fn species_world() -> World {
    let wood =
        |extra: &'static [(&'static str, &'static str)]| -> Vec<(&'static str, &'static str)> {
            let mut v = vec![("landuse", "forest")];
            v.extend_from_slice(extra);
            v
        };
    let tagged: Vec<Vec<(&str, &str)>> = vec![
        wood(&[("species", "Quercus robur")]),
        wood(&[("genus", "Fagus")]),
        wood(&[("species", "Picea abies"), ("genus", "Fagus")]),
        wood(&[("species", "Quercus robur; Fagus sylvatica")]),
        wood(&[]),
    ];
    let areas: Vec<Area<'_>> = tagged
        .iter()
        .enumerate()
        .map(|(i, t)| {
            (
                i64::try_from(i).unwrap() + 1,
                100.0 + 200.0 * f64::from(u32::try_from(i).unwrap()),
                500.0,
                80.0,
                t.as_slice(),
            )
        })
        .collect();
    World::new(Some(&|_, _| 10), &areas)
}

#[test]
fn osm_names_the_species_of_a_forest() {
    let f = species_world().forest();
    assert_eq!(f.osm_species((100.0, 500.0)), ["quercusrobur"]);
    assert_eq!(f.osm_species((300.0, 500.0)), ["fagus"], "genus only");
    assert_eq!(
        f.osm_species((500.0, 500.0)),
        ["piceaabies"],
        "the species wins over the genus"
    );
    assert_eq!(
        f.osm_species((700.0, 500.0)),
        ["quercusrobur", "fagussylvatica"]
    );
    assert!(f.osm_species((900.0, 500.0)).is_empty(), "untagged");
    assert!(f.osm_species((500.0, 900.0)).is_empty(), "no area");
    assert_eq!(f.osm_species((f64::NAN, 1.0)), NONE);
}

#[test]
fn the_species_follow_the_area_that_wins() {
    // a small untagged forest on top of a large one that names pines: it clears the species
    let w = World::new(
        Some(&|_, _| 10),
        &[
            (
                1,
                500.0,
                500.0,
                400.0,
                &[("landuse", "forest"), ("species", "Pinus sylvestris")],
            ),
            (2, 500.0, 500.0, 50.0, FOREST_TAGS),
        ],
    );
    let f = w.forest();
    assert_eq!(f.osm_species((200.0, 500.0)), ["pinussylvestris"]);
    assert_eq!(f.osm_species((500.0, 500.0)), NONE);
}

#[test]
fn the_species_of_tags_are_bounded_and_skip_the_unusable() {
    let t = tags(&[("species", "; 12 ; Abies alba L.;;Abies  alba")]);
    assert_eq!(osm_species(&t), ["abiesalba"]);
    let long = (0..100)
        .map(|i| format!("Genus{}", "x".repeat(i)))
        .collect::<Vec<_>>()
        .join(";");
    // digits are not letters: every part is "genus" plus x: distinct names, at most 8 of them
    let t = tags(&[("species", long.as_str())]);
    assert_eq!(osm_species(&t).len(), 8);
    // no usable species: the genus is read
    let t = tags(&[("species", "1;2"), ("genus", "Larix")]);
    assert_eq!(osm_species(&t), ["larix"]);
    assert_eq!(osm_species(&tags(&[("name", "Quercus")])), NONE);
}

#[test]
fn the_signed_distance_is_positive_inside_and_negative_outside() {
    // forest west of x = 500, cells of 1 m
    let f = Forest::from_fn(1000, 1.0, |col, _| col < 500);
    let at = |x: f64| f.signed_edge_m((x, 500.0));
    assert!((at(490.0) - 10.0).abs() < 1.5, "{}", at(490.0));
    assert!((at(510.0) + 10.0).abs() < 1.5, "{}", at(510.0));
    // half a cell from 0 at both sides of the outline, and no jump across it
    assert!((at(499.5) - 0.5).abs() < 0.01 && (at(500.5) + 0.5).abs() < 0.01);
    assert!((at(499.9) - at(500.1)).abs() < 0.5);
    // monotone between
    let mut last = f64::INFINITY;
    for i in 0..=80 {
        let v = at(480.0 + f64::from(i) * 0.5);
        assert!(v <= last + 1e-9, "{v} after {last} at step {i}");
        last = v;
    }
    assert!(f.signed_edge_m((f64::NAN, 1.0)).abs() < 1e-9);
}

#[test]
fn a_wood_that_is_only_diagonally_near_is_found() {
    // one forest cell at (30, 30); the places around it are one and two cells away on the diagonal
    let f = Forest::from_fn(60, 1.0, |col, row| col == 30 && row == 30);
    let w = f.wood((30.5, 30.5)).unwrap();
    for (x, y) in [(29.5, 29.5), (31.5, 29.5), (29.5, 31.5), (31.5, 31.5)] {
        assert_eq!(f.wood((x, y)), Some(w), "one diagonal step from {x},{y}");
    }
    for (x, y) in [(28.5, 28.5), (32.5, 32.5), (28.5, 32.5), (32.5, 28.5)] {
        assert_eq!(f.wood((x, y)), Some(w), "two diagonal steps from {x},{y}");
    }
}

#[test]
fn the_signed_distance_is_right_on_a_slanted_outline() {
    // forest below the line x + y = 400.5 (between the cell centres)
    let f = Forest::from_fn(400, 1.0, |col, row| col + row < 400);
    for (x, y) in [
        (150.5, 220.5),
        (170.5, 200.5),
        (190.5, 190.5),
        (120.5, 280.5),
        (200.5, 250.5),
    ] {
        let truth = (400.5 - (x + y)) / std::f64::consts::SQRT_2;
        if truth.abs() > 40.0 {
            continue;
        }
        let got = f.signed_edge_m((x, y));
        assert!(
            (got - truth).abs() <= 1.5,
            "at {x},{y}: {got} against {truth}"
        );
    }
}

#[test]
fn the_signed_distance_is_right_on_a_round_outline() {
    // forest inside a circle of 150 m around (200, 200)
    let radius = 150.0;
    let f = Forest::from_fn(400, 1.0, |col, row| {
        (f64::from(col) + 0.5 - 200.0).hypot(f64::from(row) + 0.5 - 200.0) < radius
    });
    let mut checked = 0;
    for deg in (0..360).step_by(15) {
        let a = f64::from(deg).to_radians();
        for d in [132.0, 140.0, 145.0, 155.0, 160.0, 168.0] {
            let (x, y) = (200.0 + d * a.cos(), 200.0 + d * a.sin());
            let got = f.signed_edge_m((x, y));
            assert!(
                (got - (radius - d)).abs() <= 1.5,
                "at {x},{y}: {got} against {}",
                radius - d
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 24 * 6);
}

#[test]
fn equal_areas_with_different_species_have_the_winner_of_the_leaf_type() {
    let tagged = |a: &'static str, b: &'static str| -> Vec<Area<'static>> {
        let first: &'static [(&'static str, &'static str)] = Box::leak(
            vec![
                ("landuse", "forest"),
                ("leaf_type", "broadleaved"),
                ("species", a),
            ]
            .into_boxed_slice(),
        );
        let second: &'static [(&'static str, &'static str)] = Box::leak(
            vec![
                ("landuse", "forest"),
                ("leaf_type", "needleleaved"),
                ("species", b),
            ]
            .into_boxed_slice(),
        );
        vec![
            (1, 500.0, 500.0, 100.0, first),
            (2, 500.0, 500.0, 100.0, second),
        ]
    };
    let f = World::new(Some(&|_, _| 10), &tagged("Quercus robur", "Picea abies")).forest();
    // the area read first wins both
    assert_eq!(f.osm_leaf((500.0, 500.0)), Some(Leaf::Broadleaved));
    assert_eq!(f.osm_species((500.0, 500.0)), ["quercusrobur"]);
    let f = World::new(Some(&|_, _| 10), &tagged("Picea abies", "Quercus robur")).forest();
    assert_eq!(f.osm_leaf((500.0, 500.0)), Some(Leaf::Broadleaved));
    assert_eq!(f.osm_species((500.0, 500.0)), ["piceaabies"]);
}

#[test]
fn an_all_forest_map_has_no_edge() {
    let f = Forest::from_fn(50, 1.0, |_, _| true);
    assert!(f.signed_edge_m((25.0, 25.0)) > 100.0);
    assert!(f.signed_edge_m((0.2, 0.2)) > 100.0, "the border is no edge");
    let w = f.wood((10.5, 10.5)).unwrap();
    assert_eq!(w.first_cell, (0, 0));
    assert!((w.area_m2 - 2500.0).abs() < 1e-6);
    let empty = Forest::from_fn(50, 1.0, |_, _| false);
    assert!(empty.signed_edge_m((25.0, 25.0)) < -100.0);
    assert_eq!(empty.wood((25.0, 25.0)), None);
}

#[test]
fn a_wood_one_cell_wide_is_found() {
    let f = Forest::from_fn(100, 1.0, |col, _| col == 50);
    let w = f.wood((50.5, 20.5)).unwrap();
    assert!((w.area_m2 - 100.0).abs() < 1e-6);
    assert_eq!(w.first_cell, (50, 0));
    assert_eq!(f.wood((53.5, 20.5)), Some(w), "from a few cells away");
    assert_eq!(f.wood((47.5, 99.5)), Some(w));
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
    let mut w = World::new(Some(&|_, _| 10), &[]);
    // no stands: the floor beside the lot is the band's (design 9.9)
    w.p.fills.push(override_fill("forest", 4.5, 250.0));
    let lot = unpaved_lot(500.0, 500.0, 30.0);
    let mut surfaces = w.surfaces();
    surfaces.fill_polygon(&lot.outer, &lot.holes, SurfaceClass::Grass);
    let f = forest(&w.p, &w.hm, &w.sources(), &surfaces, &[lot]).unwrap();
    assert!(!f.is_forest((500.0, 500.0)));
    assert!(f.is_forest((600.0, 500.0)));
    world_floor(&mut surfaces, &w, &f, &default_bands(Climate::Temperate));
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
        "{}\n[[vegetation.band]]\nbelow_m = -50.0\ntrees = {{ picea = 1.0 }}\n[[vegetation.band]]\nbelow_m = 0.0\n\
         trees = {{ picea = 1.0 }}\n[[vegetation.band]]\nbelow_m = 800.0\ntrees = {{ picea = 1.0 }}\n",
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

// ---- the fill table ----

/// OSM data built from map positions.
struct Osm {
    data: OsmData,
    geo: MapGeo,
    next_node: i64,
}

impl Osm {
    fn new(p: &Project) -> Osm {
        Osm {
            data: OsmData::default(),
            geo: MapGeo::new(p).unwrap(),
            next_node: 1_000_000,
        }
    }

    fn node(&mut self, x: f64, y: f64, pairs: &[(&str, &str)]) -> i64 {
        let (lat, lon) = self.geo.to_geo(x, y).unwrap();
        self.next_node += 1;
        let id = self.next_node;
        self.data.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: tags(pairs),
            },
        );
        id
    }

    fn way(&mut self, id: i64, pairs: &[(&str, &str)], pts: &[(f64, f64)], closed: bool) {
        let mut nodes: Vec<i64> = pts.iter().map(|&(x, y)| self.node(x, y, &[])).collect();
        if closed {
            nodes.push(*nodes.first().unwrap());
        }
        self.data.ways.insert(
            id,
            Way {
                id,
                nodes,
                tags: tags(pairs),
            },
        );
    }

    fn rect(&mut self, id: i64, pairs: &[(&str, &str)], x0: f64, y0: f64, x1: f64, y1: f64) {
        self.way(id, pairs, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], true);
    }
}

/// The objects of one fill family (`forest`, `orchard`...): the id's feature starts with `<name>:` or `<name>/`.
fn of<'a>(objects: &'a [GeneratedObject], name: &str) -> Vec<&'a GeneratedObject> {
    objects
        .iter()
        .filter(|o| {
            let f = &o.id.feature;
            f.starts_with(&format!("{name}:")) || f.starts_with(&format!("{name}/"))
        })
        .collect()
}

/// The objects of the corner tile (0, 0), 0 to 256 m: what a test of a rule for each plant needs, at the least cost.
fn corner(v: &Veg) -> Vec<GeneratedObject> {
    v.run(0.0, 0.0, 255.0, 255.0)
}

/// No two objects have the same id.
fn assert_unique_ids(objects: &[GeneratedObject]) {
    let mut seen = std::collections::BTreeSet::new();
    for o in objects {
        assert!(seen.insert(format!("{:?}", o.id)), "id twice: {:?}", o.id);
    }
}

fn within_box(o: &GeneratedObject, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
    inside(o.x, o.y, x0, x1, y0, y1)
}

fn forest_cover(x: f64, y: f64) -> u8 {
    if inside(x, y, 100.0, 900.0, 100.0, 900.0) {
        10
    } else {
        30
    }
}

/// The species that have forest models of all three size classes under the project's climate: only their trees show
/// the shares of the sizes of an age.
fn species_with_all_sizes(v: &Veg) -> Vec<String> {
    let has = |species: &str, size: u8| {
        v.tags.values().any(|t| {
            t.species == species
                && t.kind == ModelKind::Tree
                && t.variant.is_none()
                && t.size == size
                && t.stand == naves_core::vegetation::tags::Stand::Forest
                && t.climate.contains(&v.p.climate)
        })
    };
    let all: std::collections::BTreeSet<&str> =
        v.tags.values().map(|t| t.species.as_str()).collect();
    all.into_iter()
        .filter(|s| (1..=3).all(|size| has(s, size)))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_default_forest_is_spaced_by_its_crowns() {
    // design 9.9 replaced the 250 trees per ha and the sizes 50:35:15 of 5.5: the trees stand a crown apart and the
    // sizes follow the age of the stand (the fill of a project keeps the old numbers, see
    // `a_fill_of_the_project_keeps_its_spacing`)
    let v = plain(project(), Some(&forest_cover));
    let objects = v.run(100.0, 100.0, 900.0, 900.0);
    assert_unique_ids(&objects);
    let trees = forest_trees(&objects, 300.0, 556.0);
    assert!(trees.iter().all(|o| v.tag(o).kind == ModelKind::Tree));
    // at the closest k (the project has no variation) every pair keeps 0.65 of its crowns, and at least 3 m; the
    // old 250 trees per hectare at 4.5 m do not
    let mut nearest = f64::INFINITY;
    for (i, a) in trees.iter().enumerate() {
        for b in trees.iter().skip(i + 1) {
            let d = (a.x - b.x).hypot(a.y - b.y);
            assert!(d >= 3.0 - 1.0e-9, "two trees {d} m apart");
            nearest = nearest.min(d / (crown_of(&v, a) + crown_of(&v, b)));
        }
    }
    assert!(
        (0.65 - 1.0e-9..=0.65 * 1.15).contains(&nearest),
        "the nearest pair keeps {nearest} of its crowns"
    );
    // the sizes follow the age of the stand, in the trees of species that have all three sizes
    let qualified = species_with_all_sizes(&v);
    assert!(qualified.len() >= 3, "{qualified:?}");
    let seed = v.p.vegetation.seed;
    // per age: trees by size, pooled over the stands with enough such trees
    let mut by_stand: BTreeMap<u64, (Age, [usize; 3])> = BTreeMap::new();
    for o in of(&objects, "forest") {
        let t = v.tag(o);
        if !qualified.contains(&t.species) {
            continue;
        }
        let at = (o.x, o.y);
        let s = stand_at(seed, &v.p.scale, v.forest.wood(at), at);
        let entry = by_stand.entry(s.key).or_insert((s.age, [0; 3]));
        entry.1[usize::from(t.size - 1)] += 1;
    }
    let mut pooled: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for (age, sizes) in by_stand
        .values()
        .filter(|(_, s)| s.iter().sum::<usize>() >= 60)
    {
        let name = match age {
            Age::Young => "young",
            Age::Middle => "middle",
            Age::Old => "old",
        };
        let sum = sizes.iter().sum::<usize>() as f64;
        let share: Vec<f64> = sizes.iter().map(|n| *n as f64 / sum).collect();
        let wanted: [f64; 3] = match age {
            Age::Young => [0.80, 0.20, 0.0],
            Age::Middle => [0.15, 0.70, 0.15],
            Age::Old => [0.05, 0.25, 0.70],
        };
        for (got, want) in share.iter().zip(wanted) {
            assert!(
                (got - want).abs() <= 0.2,
                "a {name} stand has sizes {share:?}, wanted {wanted:?}"
            );
        }
        let pool = pooled.entry(name).or_default();
        for (p, n) in pool.iter_mut().zip(sizes) {
            *p += n;
        }
    }
    for (name, wanted) in [
        ("young", [0.80, 0.20, 0.0]),
        ("middle", [0.15, 0.70, 0.15]),
        ("old", [0.05, 0.25, 0.70]),
    ] {
        let sizes = pooled
            .get(name)
            .unwrap_or_else(|| panic!("no {name} stand"));
        let sum = sizes.iter().sum::<usize>() as f64;
        for (n, want) in sizes.iter().zip(wanted) {
            let got = *n as f64 / sum;
            assert!(
                (got - want).abs() <= 0.1,
                "{name} stands have the size shares {sizes:?}, wanted {wanted:?}"
            );
        }
    }
    // nothing but meadow outside
    assert!(
        of(&v.run(0.0, 0.0, 90.0, 90.0), "forest")
            .iter()
            .all(|o| !within_box(o, 0.0, 0.0, 99.0, 99.0))
    );
}

#[test]
fn edges_get_bushes_and_small_trees() {
    let v = plain(project(), Some(&forest_cover));
    let objects = v.run(100.0, 300.0, 400.0, 700.0);
    let edge: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| within_box(o, 0.0, 300.0, 400.0, 700.0))
        .collect();
    assert!(edge.len() >= 8, "{} edge objects", edge.len());
    // design 9.9: the edge reaches from 10 m real outside the shifted outline to 18 m inside it, the forest's own
    // trees begin 10 m inside it (the noise moves the outline by up to 6 m real)
    let input = v.input();
    assert!(
        edge.iter()
            .all(|o| (-16.0 - 1.0e-6..=24.0 + 1.0e-6).contains(&plain_real_m(&v, o))),
        "{:?}",
        edge.iter()
            .map(|o| plain_real_m(&v, o))
            .fold(f64::MAX, f64::min)
    );
    assert!(edge.iter().any(|o| v.tag(o).kind == ModelKind::Bush));
    let inner: Vec<_> = of(&objects, "forest")
        .into_iter()
        .filter(|o| within_box(o, 0.0, 300.0, 400.0, 700.0))
        .collect();
    assert!(inner.len() > 100);
    assert!(
        inner
            .iter()
            .all(|o| edge_real_m(&input, (o.x, o.y)) >= 10.0),
        "forest trees closer than 10 m real to the shifted outline"
    );
    assert!(
        edge.iter()
            .all(|o| (-10.0..=18.0).contains(&edge_real_m(&input, (o.x, o.y)))),
        "edge objects farther from the shifted outline than the edge reaches"
    );
    assert!(
        edge.iter()
            .filter(|o| v.tag(o).kind == ModelKind::Tree)
            .all(|o| v.tag(o).size <= 2 || is_fruit(&v, o))
    );
    // the undergrowth lies inside the forest and is bushes only
    let under: Vec<_> = of(&objects, "undergrowth")
        .into_iter()
        .filter(|o| within_box(o, 120.0, 300.0, 400.0, 700.0))
        .collect();
    assert_ne!(under.len(), 0);
    assert!(under.iter().all(|o| v.tag(o).kind == ModelKind::Bush));
}

fn road_strip(y: f64, half: f64) -> Surroundings {
    let line = vec![(0.0, y), (1000.0, y)];
    Surroundings {
        lines: vec![BuiltLine {
            id: "osm/way/1".to_string(),
            kind: LineKind::Road,
            original: line.clone(),
            built: vec![line.clone()],
            half_width_m: half,
            unpaved: false,
            main: false,
        }],
        kept: vec![KeptShape {
            kind: KeepKind::Road,
            outline: Outline::Strip { line, half_m: half },
            trees_m: 3.0,
            bushes_m: 1.0,
            way: None,
            crown_air_m: None,
        }],
    }
}

#[test]
fn a_forest_road_has_trees_3_m_from_its_edge_and_none_on_it() {
    let v = Veg::new(
        project(),
        Some(&forest_cover),
        OsmData::default(),
        road_strip(500.0, 3.0),
        flat_sized(1000.0),
    );
    let objects = v.run(100.0, 400.0, 900.0, 600.0);
    let forest_trees: Vec<_> = of(&objects, "forest");
    assert!(forest_trees.len() > 100);
    for o in &objects {
        let d = (o.y - 500.0).abs();
        let keep = if v.tag(o).kind == ModelKind::Tree {
            6.0
        } else {
            4.0
        };
        assert!(d >= keep - 1.0e-6, "{} at {d} m from the middle", o.model);
    }
    let near = forest_trees
        .iter()
        .filter(|o| (6.0..8.5).contains(&(o.y - 500.0).abs()))
        .count();
    assert!(near >= 5, "{near} trees along the road edge");
}

/// The distinct values of `v`, ascending, within 0.05 of each other counted as one.
fn distinct(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for x in v {
        if out.last().is_none_or(|l| x - l > 0.05) {
            out.push(x);
        }
    }
    out
}

#[test]
fn an_orchard_is_in_rows() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.rect(10, &[("landuse", "orchard")], 200.0, 300.0, 320.0, 348.0);
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(200.0, 300.0, 320.0, 348.0);
    let trees = of(&objects, "orchard");
    assert!(trees.len() > 80, "{} trees", trees.len());
    assert!(trees.iter().all(|o| v.tag(o).fruit));
    let rows = distinct(trees.iter().map(|o| o.y).collect());
    assert_eq!(rows.len(), 6, "{rows:?}");
    assert!(rows.windows(2).all(|w| (w[1] - w[0] - 8.0).abs() < 0.05));
    for row in rows {
        let xs = distinct(
            trees
                .iter()
                .filter(|o| (o.y - row).abs() < 0.05)
                .map(|o| o.x)
                .collect(),
        );
        assert!(xs.len() >= 15, "{} trees in the row", xs.len());
        assert!(xs.windows(2).all(|w| (w[1] - w[0] - 6.0).abs() < 0.05));
    }
}

#[test]
fn a_vineyard_is_rows_of_bushes() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.rect(11, &[("landuse", "vineyard")], 600.0, 600.0, 660.0, 630.0);
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(600.0, 600.0, 660.0, 630.0);
    let bushes = of(&objects, "vineyard");
    assert!(bushes.len() > 100, "{} bushes", bushes.len());
    assert!(bushes.iter().all(|o| v.tag(o).kind == ModelKind::Bush));
    let rows = distinct(bushes.iter().map(|o| o.y).collect());
    assert!(rows.len() >= 14, "{rows:?}");
    assert!(rows.windows(2).all(|w| (w[1] - w[0] - 2.0).abs() < 0.05));
}

#[test]
fn a_hedge_is_every_1_5_m() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.way(
        12,
        &[("barrier", "hedge")],
        &[(300.0, 300.0), (360.0, 300.0)],
        false,
    );
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(300.0, 290.0, 360.0, 310.0);
    let mut hedge = of(&objects, "hedge");
    hedge.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(hedge.len() >= 39, "{} plants", hedge.len());
    assert!(hedge.iter().all(|o| v.tag(o).hedge));
    for w in hedge.windows(2) {
        assert!(
            (w[1].x - w[0].x - 1.5).abs() < 0.01,
            "{} {}",
            w[0].x,
            w[1].x
        );
        assert!((w[1].y - w[0].y).abs() > 0.5, "sides alternate by 0.3 m");
    }
    assert!(
        hedge
            .iter()
            .all(|o| ((o.y - 300.0).abs() - 0.3).abs() < 0.01)
    );
}

#[test]
fn a_tree_row_keeps_8_m_at_any_scale() {
    for scale in [0.5, 0.25] {
        let mut p = project();
        p.scale.horizontal = scale;
        let mut osm = Osm::new(&p);
        osm.way(
            13,
            &[("natural", "tree_row")],
            &[(100.0, 250.0), (260.0, 250.0)],
            false,
        );
        let v = Veg::new(
            p,
            None,
            osm.data,
            Surroundings::default(),
            flat_sized(2000.0 * scale),
        );
        let objects = v.run(100.0, 240.0, 260.0, 260.0);
        let mut row = of(&objects, "tree_row");
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(
            (20..=21).contains(&row.len()),
            "{} trees at {scale}",
            row.len()
        );
        for w in row.windows(2) {
            assert!((w[1].x - w[0].x - 8.0).abs() < 0.01, "at scale {scale}");
        }
        assert!(
            row.iter()
                .all(|o| v.tag(o).kind == ModelKind::Tree && v.tag(o).leaf == Leaf::Broadleaved)
        );
    }
}

#[test]
fn a_single_osm_tree_uses_its_species() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.node(
        200.0,
        200.0,
        &[("natural", "tree"), ("species", "Quercus robur")],
    );
    osm.node(300.0, 200.0, &[("natural", "tree"), ("genus", "Fagus")]);
    osm.node(
        400.0,
        200.0,
        &[("natural", "tree"), ("leaf_type", "needleleaved")],
    );
    osm.node(500.0, 200.0, &[("natural", "tree")]);
    osm.node(
        600.0,
        200.0,
        &[("natural", "tree"), ("species", "Dracaena draco")],
    );
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(150.0, 150.0, 650.0, 250.0);
    let trees = of(&objects, "single_tree");
    assert_eq!(trees.len(), 5);
    let at = |x: f64| trees.iter().find(|o| (o.x - x).abs() < 1.0).unwrap();
    assert!(v.tag(at(200.0)).species.starts_with("quercusrobur"));
    assert!(v.tag(at(300.0)).species.starts_with("fagus"));
    assert_eq!(v.tag(at(400.0)).leaf, Leaf::Needleleaved);
    assert_eq!(v.tag(at(500.0)).kind, ModelKind::Tree);
    // a species the tags do not know falls back to the band
    assert_eq!(v.tag(at(600.0)).kind, ModelKind::Tree);
    assert!(trees.iter().all(|o| v.tag(o).size == 3));
}

#[test]
fn a_park_gets_scattered_trees_unless_osm_maps_them() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.rect(20, &[("leisure", "park")], 100.0, 100.0, 220.0, 220.0);
    osm.rect(21, &[("leisure", "garden")], 400.0, 100.0, 520.0, 220.0);
    osm.node(460.0, 160.0, &[("natural", "tree")]);
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(100.0, 100.0, 520.0, 220.0);
    let park = of(&objects, "park");
    let first = park
        .iter()
        .filter(|o| within_box(o, 100.0, 100.0, 220.0, 220.0))
        .count();
    // 14400 m2 at one tree per 600 m2
    assert!((12..=40).contains(&first), "{first} trees");
    assert_eq!(
        park.iter()
            .filter(|o| within_box(o, 400.0, 100.0, 520.0, 220.0))
            .count(),
        0
    );
    assert_eq!(of(&objects, "single_tree").len(), 1);
}

fn stream(original_y: f64, built_y: f64) -> Surroundings {
    let line = |y: f64| vec![(0.0, y), (1000.0, y)];
    Surroundings {
        lines: vec![BuiltLine {
            id: "osm/way/7".to_string(),
            kind: LineKind::Water,
            original: line(original_y),
            built: vec![line(built_y)],
            half_width_m: 1.0,
            unpaved: false,
            main: false,
        }],
        kept: vec![KeptShape {
            kind: KeepKind::WaterBank,
            outline: Outline::Strip {
                line: line(built_y),
                half_m: 1.0,
            },
            trees_m: 2.0,
            bushes_m: 0.5,
            way: None,
            crown_air_m: None,
        }],
    }
}

#[test]
fn riparian_strips_follow_the_stream_as_built() {
    let v = Veg::new(
        project(),
        Some(&|x, y| {
            if inside(x, y, 500.0, 700.0, 0.0, 1000.0) {
                10
            } else {
                30
            }
        }),
        OsmData::default(),
        stream(500.0, 520.0),
        flat_sized(1000.0),
    );
    let objects = v.run(0.0, 400.0, 1000.0, 600.0);
    let bank = of(&objects, "riparian");
    assert!(bank.len() >= 10, "{} trees", bank.len());
    for o in &bank {
        let d = (o.y - 520.0).abs();
        assert!((3.0 - 1.0e-6..=6.5).contains(&d), "{d} m from the stream");
        assert!(
            !(510.0..690.0).contains(&o.x),
            "inside the forest at {}",
            o.x
        );
        assert!(v.tag(o).riparian);
    }
}

#[test]
fn a_power_line_through_forest_is_a_strip_of_bushes() {
    let line = vec![(0.0, 500.0), (1000.0, 500.0)];
    let surr = Surroundings {
        lines: Vec::new(),
        kept: vec![KeptShape {
            kind: KeepKind::PowerLine,
            outline: Outline::Strip { line, half_m: 0.0 },
            trees_m: 15.0,
            bushes_m: 0.0,
            way: Some(77),
            crown_air_m: None,
        }],
    };
    let v = Veg::new(
        project(),
        Some(&|x, y| {
            if inside(x, y, 300.0, 700.0, 100.0, 900.0) {
                10
            } else {
                30
            }
        }),
        OsmData::default(),
        surr,
        flat_sized(1000.0),
    );
    let objects = v.run(0.0, 400.0, 1000.0, 600.0);
    let strip = of(&objects, "corridor_scrub");
    assert!(strip.len() >= 5, "{} bushes", strip.len());
    for o in &strip {
        assert_eq!(v.tag(o).kind, ModelKind::Bush);
        assert!((o.y - 500.0).abs() <= 15.5);
        assert!(
            (280.0..=720.0).contains(&o.x),
            "outside the forest at {}",
            o.x
        );
    }
    for o in of(&objects, "forest") {
        assert!(
            (o.y - 500.0).abs() >= 15.0 - 1.0e-6,
            "a tree under the line"
        );
    }
}

#[test]
fn osm_leaf_type_wins_over_the_band() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.rect(
        30,
        &[("landuse", "forest"), ("leaf_type", "needleleaved")],
        100.0,
        100.0,
        450.0,
        500.0,
    );
    osm.rect(
        31,
        &[("landuse", "forest"), ("leaf_type", "broadleaved")],
        550.0,
        100.0,
        900.0,
        500.0,
    );
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(100.0, 100.0, 900.0, 500.0);
    let leaf = |x0: f64, x1: f64, which: Leaf| {
        let all: Vec<_> = of(&objects, "forest")
            .into_iter()
            .filter(|o| within_box(o, x0, 100.0, x1, 500.0))
            .collect();
        let right = all.iter().filter(|o| v.tag(o).leaf == which).count();
        (all.len(), right)
    };
    let (n, right) = leaf(100.0, 450.0, Leaf::Needleleaved);
    assert!(n > 200, "{n} trees");
    assert_eq!(n, right, "all needle-leaved");
    let (n, right) = leaf(550.0, 900.0, Leaf::Broadleaved);
    assert!(n > 200);
    assert_eq!(n, right, "all broad-leaved");
}

#[test]
fn only_young_growth_on_fresh_earthwork() {
    let base = flat_sized(1000.0);
    let mut shaped = base.clone();
    let cell = f64::from(shaped.cell_m);
    for row in 0..256_usize {
        for col in 0..256_usize {
            let (x, y) = (col as f64 * cell, row as f64 * cell);
            if inside(x, y, 200.0, 400.0, 200.0, 400.0) {
                shaped.h[row * 256 + col] += 1.5;
            }
        }
    }
    let v = Veg::with_base(
        project(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        shaped,
        &base,
    );
    let objects = v.run(200.0, 200.0, 700.0, 400.0);
    let trees = |x0: f64, x1: f64| -> Vec<u8> {
        objects
            .iter()
            .filter(|o| within_box(o, x0, 215.0, x1, 385.0) && v.tag(o).kind == ModelKind::Tree)
            .map(|o| v.tag(o).size)
            .collect()
    };
    let moved = trees(215.0, 385.0);
    assert!(moved.len() > 100, "{} trees", moved.len());
    assert!(
        moved.iter().all(|s| *s <= 2),
        "full-grown trees on fresh earthwork"
    );
    let untouched = trees(500.0, 700.0);
    assert!(untouched.contains(&3));
}

fn near_water(x: f64, y: f64) -> Surroundings {
    let r = 20.0;
    Surroundings {
        lines: Vec::new(),
        kept: vec![KeptShape {
            kind: KeepKind::WaterBank,
            outline: Outline::Ring {
                outer: vec![
                    (x - r, y - r),
                    (x + r, y - r),
                    (x + r, y + r),
                    (x - r, y + r),
                ],
                holes: Vec::new(),
            },
            trees_m: 2.0,
            bushes_m: 0.5,
            way: None,
            crown_air_m: None,
        }],
    }
}

fn species_at(v: &Veg, at: (f64, f64)) -> Vec<String> {
    let input = v.input();
    let preset = project_presets(&v.p)["single_tree"].clone();
    (0..400)
        .filter_map(|i| choose_model(&input, &preset, at, f64::from(i) / 400.0))
        .map(|m| v.tag_of(&m).species.clone())
        .collect()
}

impl Veg {
    fn tag_of(&self, model: &str) -> &TreeTags {
        self.tags.get(model).unwrap()
    }
}

fn is_palm_fig_oleander(species: &str) -> bool {
    ["phoenix", "ficus", "nerium"]
        .iter()
        .any(|p| species.starts_with(p))
}

#[test]
fn no_palms_in_the_alps() {
    // temperate climate on a mountain: never
    let mut p = project();
    p.scale.height = 1.0;
    let mut hm = flat_sized(1000.0);
    hm.h.iter_mut().for_each(|h| *h = 1500.0);
    let v = Veg::new(p, None, OsmData::default(), near_water(500.0, 500.0), hm);
    let species = species_at(&v, (500.0, 500.0));
    assert!(species.len() > 100);
    assert!(
        species.iter().all(|s| !is_palm_fig_oleander(s)),
        "{species:?}"
    );

    // dry climate: only near water or settlements
    let mut p = project();
    p.climate = Climate::Dry;
    let far = Veg::new(
        p.clone(),
        None,
        OsmData::default(),
        near_water(100.0, 100.0),
        flat_sized(1000.0),
    );
    let species = species_at(&far, (800.0, 800.0));
    assert!(species.len() > 100);
    assert!(
        species.iter().all(|s| !is_palm_fig_oleander(s)),
        "{species:?}"
    );
    let wet = Veg::new(
        p,
        None,
        OsmData::default(),
        near_water(500.0, 500.0),
        flat_sized(1000.0),
    );
    let species = species_at(&wet, (560.0, 500.0));
    assert!(
        species.iter().any(|s| is_palm_fig_oleander(s)),
        "{species:?}"
    );
}

#[test]
fn nothing_above_the_tree_line() {
    let mut p = project();
    p.scale.height = 1.0;
    let mut hm = flat_sized(1000.0);
    for row in 0..256_usize {
        for col in 0..256_usize {
            if col >= 130 {
                hm.h[row * 256 + col] = 2100.0;
            } else {
                hm.h[row * 256 + col] = 1500.0;
            }
        }
    }
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        hm,
    );
    let objects = v.run(100.0, 100.0, 900.0, 300.0);
    for name in ["forest", "forest_edge", "undergrowth"] {
        let all = of(&objects, name);
        assert!(
            all.iter().any(|o| o.x < 480.0),
            "no {name} below the tree line"
        );
        assert!(
            all.iter().all(|o| o.x < 520.0),
            "{name} above the tree line"
        );
    }
}

/// Whether the project file of `p` is accepted (parsing validates).
fn valid(p: &Project) -> bool {
    Project::parse(&toml::to_string(p).unwrap()).is_ok()
}

#[test]
fn a_preset_from_the_project_replaces_the_default() {
    let custom = naves_core::fill::FillPreset {
        id: "forest".into(),
        form: Form::Tree,
        models: Vec::new(),
        spacing_m: 8.0,
        density_per_ha: 40.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        at_max_slope: None,
        scale: (1.0, 1.0),
        tilt_deg: 0.0,
        crowns: false,
    };
    let all = presets(Climate::Temperate, std::slice::from_ref(&custom));
    assert_eq!(all["forest"], custom);
    assert_eq!(all.len(), PRESET_IDS.len());
    for id in PRESET_IDS {
        assert!(all.contains_key(id), "{id}");
        assert_eq!(all[id].id, id);
    }
    let others = presets(Climate::Temperate, &[]);
    assert_eq!(others["scrub"], all["scrub"]);
    assert_ne!(others["forest"], all["forest"]);

    // from a project file, and it is used
    let mut p = project();
    p.fills.push(FillSetting {
        id: "forest".into(),
        form: FillForm::Tree,
        spacing_m: 8.0,
        density_per_ha: 40.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: BTreeMap::new(),
    });
    assert!(valid(&p));
    let text = toml::to_string(&p).unwrap();
    assert!(text.contains("[[fill]]"), "{text}");
    assert_eq!(Project::parse(&text).unwrap().fills, p.fills);
    assert_eq!(project_presets(&p)["forest"].density_per_ha, 40.0);
    let v = plain(p, Some(&forest_cover));
    let objects = v.run(300.0, 300.0, 500.0, 500.0);
    let n = of(&objects, "forest")
        .into_iter()
        .filter(|o| within_box(o, 300.0, 300.0, 500.0, 500.0))
        .count();
    assert!((110..=210).contains(&n), "{n} trees in 4 ha at 40 per ha");

    // a bad one is refused
    let mut bad = project();
    bad.fills.push(FillSetting {
        id: "forest".into(),
        form: FillForm::Tree,
        spacing_m: 0.1,
        density_per_ha: 40.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: BTreeMap::new(),
    });
    assert!(!valid(&bad));
    bad.fills[0].spacing_m = 5.0;
    bad.fills[0].max_slope_deg = 120.0;
    assert!(!valid(&bad));
    bad.fills[0].max_slope_deg = 45.0;
    bad.fills[0].id = "bogus".into();
    assert!(!valid(&bad));
    bad.fills[0].id = "forest".into();
    assert!(valid(&bad));
    assert!(
        Project::parse(&text.replace("form = \"tree\"", "form = \"shrub\"")).is_err(),
        "an unknown form"
    );
}

#[test]
fn winter_variants_only_on_snow_under_cold() {
    let mut p = project();
    p.climate = Climate::Cold;
    let v = plain(
        p,
        Some(&|x, _| {
            if x > 500.0 { 70 } else { 30 }
        }),
    );
    let input = v.input();
    let preset = project_presets(&v.p)["single_tree"].clone();
    for i in 0..100 {
        let r = f64::from(i) / 100.0;
        let snowy = tags_variant(&v, choose_model(&input, &preset, (800.0, 500.0), r));
        assert!(
            matches!(
                snowy,
                Some(
                    naves_core::vegetation::tags::Variant::Winter
                        | naves_core::vegetation::tags::Variant::Frozen
                )
            ),
            "{snowy:?}"
        );
        assert_eq!(
            tags_variant(&v, choose_model(&input, &preset, (200.0, 500.0), r)),
            None
        );
    }
    // a temperate map never uses a variant
    let t = plain(project(), Some(&|_, _| 70));
    let input = t.input();
    let preset = project_presets(&t.p)["single_tree"].clone();
    for i in 0..100 {
        let model = choose_model(&input, &preset, (500.0, 500.0), f64::from(i) / 100.0);
        assert_eq!(tags_variant(&t, model), None);
    }
}

fn tags_variant(v: &Veg, model: Option<String>) -> Option<naves_core::vegetation::tags::Variant> {
    v.tag_of(&model.unwrap()).variant
}

#[test]
fn the_share_follows_forest_and_band() {
    let v = plain(project(), Some(&forest_cover));
    let input = v.input();
    assert!(share_at(&input, "forest", (500.0, 500.0)) > 0.99);
    assert!(share_at(&input, "forest", (50.0, 50.0)) < 0.01);
    assert!(share_at(&input, "undergrowth", (500.0, 500.0)) > 0.99);
    assert!(share_at(&input, "forest_edge", (500.0, 500.0)) < 0.01);
    assert!(share_at(&input, "forest_edge", (103.0, 500.0)) > 0.5);
    assert!(share_at(&input, "riparian", (500.0, 500.0)) < 0.01);
    assert!(share_at(&input, "riparian", (50.0, 50.0)) > 0.99);
    assert!(share_at(&input, "scrub", (500.0, 500.0)) < 0.01);
}

#[test]
fn a_hedge_follows_the_road_as_built() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.way(
        14,
        &[("barrier", "hedge")],
        &[(300.0, 506.0), (360.0, 506.0)],
        false,
    );
    // the road was at y = 500 and was built at y = 520
    let mut surr = road_strip(520.0, 3.0);
    if let Some(line) = surr.lines.first_mut() {
        line.original = vec![(0.0, 500.0), (1000.0, 500.0)];
    }
    let v = Veg::new(p, None, osm.data, surr, flat_sized(1000.0));
    let input = v.input();
    let fills = vegetation_fills(&input);
    assert_eq!((fills.followers_moved, fills.followers_dropped), (1, 0));
    let objects = place_fills(&input, &fills, None);
    let hedge = of(&objects, "hedge");
    assert!(hedge.len() >= 30, "{} plants", hedge.len());
    // 6 m north of the old middle, so 6 m north of the new one
    assert!(
        hedge
            .iter()
            .all(|o| ((o.y - 526.0).abs() - 0.3).abs() < 0.05),
        "{:?}",
        hedge.first()
    );
}

#[test]
fn a_dry_forest_has_trees_although_it_has_solitary_models_only() {
    let mut p = project();
    p.climate = Climate::Dry;
    let v = plain(p, Some(&forest_cover));
    let objects = v.run(300.0, 300.0, 500.0, 500.0);
    let trees = of(&objects, "forest");
    assert!(trees.len() > 200, "{} trees", trees.len());
    assert!(trees.iter().all(|o| v.tag(o).kind == ModelKind::Tree));
}

/// Small clusters of tree cover that become tree groups: the boxes are a few `WorldCover` pixels wide.
fn group_cover(x: f64, y: f64) -> u8 {
    let boxes = [
        (40.0, 52.0, 40.0, 52.0),
        (110.0, 124.0, 40.0, 54.0),
        (180.0, 196.0, 40.0, 56.0),
        (40.0, 50.0, 150.0, 170.0),
        (110.0, 128.0, 150.0, 162.0),
        (180.0, 192.0, 150.0, 166.0),
    ];
    if boxes.iter().any(|b| inside(x, y, b.0, b.1, b.2, b.3)) {
        10
    } else {
        30
    }
}

#[test]
fn every_tree_group_has_a_tree() {
    for (climate, density) in [
        (Climate::Temperate, None),
        (Climate::Dry, None),
        (Climate::Cold, Some(1.0)),
        (Climate::Dry, Some(1.0)),
    ] {
        let mut p = project();
        p.climate = climate;
        if let Some(d) = density {
            p.fills.push(FillSetting {
                id: "tree_group".into(),
                form: FillForm::Tree,
                spacing_m: 4.5,
                density_per_ha: d,
                max_slope_deg: 45.0,
                half_density_from_deg: 35.0,
                scale: (0.9, 1.1),
                tilt_deg: 0.0,
                models: BTreeMap::new(),
            });
        }
        let v = plain(p, Some(&group_cover));
        let groups = v.forest.groups().to_vec();
        assert!(groups.len() >= 4, "{} groups", groups.len());
        assert!(
            groups.iter().any(|g| g.area_m2 >= 100.0),
            "a group that is a disc"
        );
        let objects = corner(&v);
        assert_unique_ids(&objects);
        let trees = of(&objects, "tree_group");
        // a group's centre tree stands alone: no two trees of the groups are nearer than the spacing
        let spacing = project_presets(&v.p)["tree_group"].spacing_m;
        for (i, a) in trees.iter().enumerate() {
            for b in trees.iter().skip(i + 1) {
                assert!(
                    (a.x - b.x).hypot(a.y - b.y) >= spacing - 1.0e-6,
                    "two group trees {:.2} m apart",
                    (a.x - b.x).hypot(a.y - b.y)
                );
            }
        }
        for g in &groups {
            let reach = (g.area_m2 / std::f64::consts::PI).sqrt() + 1.5;
            assert!(
                trees
                    .iter()
                    .any(|o| (o.x - g.at.0).hypot(o.y - g.at.1) <= reach),
                "no tree in the group at {:?} ({} m2) under {climate:?}, density {density:?}",
                g.at,
                g.area_m2
            );
        }
    }
}

#[test]
fn an_osm_tree_that_is_dropped_does_not_keep_its_park_bare() {
    let p = project();
    let mut osm = Osm::new(&p);
    osm.rect(22, &[("leisure", "park")], 100.0, 100.0, 220.0, 220.0);
    osm.node(160.0, 160.0, &[("natural", "tree")]);
    // a road 6 m south of the tree; a building where the tree would be moved to
    let mut surr = road_strip(154.0, 3.0);
    surr.kept.push(KeptShape {
        kind: KeepKind::Building,
        outline: Outline::Ring {
            outer: vec![
                (150.0, 158.0),
                (170.0, 158.0),
                (170.0, 170.0),
                (150.0, 170.0),
            ],
            holes: Vec::new(),
        },
        trees_m: 3.0,
        bushes_m: 1.0,
        way: None,
        crown_air_m: None,
    });
    let v = Veg::new(p, None, osm.data, surr, flat_sized(1000.0));
    let input = v.input();
    let fills = vegetation_fills(&input);
    assert_eq!(fills.followers_dropped, 1);
    assert!(
        fills.worst_follower_drop.is_some(),
        "the dropped tree has a site"
    );
    let objects = place_fills(&input, &fills, None);
    assert_eq!(of(&objects, "single_tree").len(), 0);
    assert!(of(&objects, "park").len() >= 10, "the park has no trees");
}

#[test]
fn placing_twice_gives_the_same_objects() {
    let v = plain(project(), Some(&forest_cover));
    assert_eq!(
        v.run(100.0, 100.0, 500.0, 500.0),
        v.run(100.0, 100.0, 500.0, 500.0)
    );
}

/// A forest area of the cache test: way id, tags and the box (x0, y0, x1, y1).
type NamedForest<'a> = (i64, &'a [(&'a str, &'a str)], (f64, f64, f64, f64));

fn cached_equals_uncached(climate: Climate) {
    let mut p = project();
    p.climate = climate;
    let mut osm = Osm::new(&p);
    osm.node(300.0, 300.0, &[("natural", "tree")]);
    // forest areas that name species (one the game has, two, one it has not) and one that names a leaf type
    let named: [NamedForest; 4] = [
        (
            11,
            &[("landuse", "forest"), ("species", "Quercus robur")],
            (400.0, 700.0, 500.0, 900.0),
        ),
        (
            12,
            &[
                ("landuse", "forest"),
                ("species", "Picea abies; Fagus sylvatica"),
            ],
            (200.0, 700.0, 400.0, 900.0),
        ),
        (
            13,
            &[("landuse", "forest"), ("genus", "Abies")],
            (0.0, 700.0, 200.0, 900.0),
        ),
        (
            14,
            &[("landuse", "forest"), ("leaf_type", "needleleaved")],
            (0.0, 500.0, 200.0, 700.0),
        ),
    ];
    for (id, pairs, (x0, y0, x1, y1)) in named {
        osm.rect(id, pairs, x0, y0, x1, y1);
    }
    let v = Veg::new(
        p,
        Some(&|x, y| {
            if inside(x, y, 0.0, 500.0, 0.0, 1000.0) {
                10
            } else if x > 800.0 {
                70
            } else {
                30
            }
        }),
        osm.data,
        near_water(700.0, 300.0),
        flat_sized(1000.0),
    );
    let input = v.input();
    let cache = ModelCache::new(&input);
    let mut all: Vec<_> = project_presets(&v.p).into_values().collect();
    for id in [
        "tree_row/fagus",
        "single_tree/quercusrobur,quercus",
        "single_tree/needleleaved",
        "tree_row/needleleaved",
    ] {
        let mut preset = project_presets(&v.p)[id.split('/').next().unwrap()].clone();
        id.clone_into(&mut preset.id);
        all.push(preset);
    }
    let mut chosen = 0;
    for preset in &all {
        for at in [
            (100.0, 100.0),
            (300.0, 300.0),
            (700.0, 320.0),
            (900.0, 500.0),
            (450.0, 800.0),
            (250.0, 800.0),
            (60.0, 800.0),
            (60.0, 600.0),
            (480.0, 880.0),
        ] {
            for i in 0..25 {
                let r = f64::from(i) / 25.0;
                let plain = choose_model(&input, preset, at, r);
                assert_eq!(
                    plain,
                    choose_model_with(&input, &cache, preset, at, r),
                    "{} at {at:?}, r {r}",
                    preset.id
                );
                chosen += usize::from(plain.is_some());
            }
        }
    }
    assert!(chosen > 500, "{chosen} models chosen");
}

#[test]
fn the_model_cache_changes_no_choice() {
    for climate in [Climate::Temperate, Climate::Cold, Climate::Dry] {
        cached_equals_uncached(climate);
    }
}

#[test]
fn a_tree_row_with_a_species_keeps_the_sizes_of_a_row() {
    let v = plain(project(), None);
    let input = v.input();
    let base = project_presets(&v.p);
    let sizes = |id: &str| -> std::collections::BTreeSet<u8> {
        let mut preset = base[id.split('/').next().unwrap()].clone();
        id.clone_into(&mut preset.id);
        (0..60)
            .filter_map(|i| choose_model(&input, &preset, (500.0, 500.0), f64::from(i) / 60.0))
            .map(|m| v.tag_of(&m).size)
            .collect()
    };
    assert_eq!(sizes("tree_row/fagus"), [1, 2, 3].into());
    assert_eq!(sizes("single_tree/fagus"), [3].into());
}

#[test]
fn a_band_with_bushes_only_is_allowed_one_with_nothing_is_refused() {
    let base = toml::to_string(&Project::new("t", LAT, LON, 2000.0)).unwrap();
    // bushes only: the dwarf-pine belt
    let t = format!(
        "{base}\n[[vegetation.band]]\nbelow_m = 500.0\ntrees = {{ picea = 1.0 }}\n\n[[vegetation.band]]\nbelow_m = 800.0\nbushes = {{ picea = 1.0 }}\n"
    );
    let p = Project::parse(&t).unwrap();
    let bands = project_bands(&p);
    assert_eq!(bands[1].trees.len(), 0);
    assert_eq!(bands[1].bushes.len(), 1);
    // neither trees nor bushes (or none with a share above 0): refused
    for bad in [
        "below_m = 500.0",
        "below_m = 500.0\ntrees = {}",
        "below_m = 500.0\ntrees = { picea = 0.0 }",
        "below_m = 500.0\ntrees = { picea = 0.0 }\nbushes = { betula = 0.0 }",
    ] {
        let t = format!("{base}\n[[vegetation.band]]\n{bad}\n");
        match Project::parse(&t) {
            Err(naves_core::project::ProjectError::Invalid(m)) => {
                assert!(
                    m.contains("vegetation.band 1") && m.contains("trees or bushes"),
                    "{bad}: {m}"
                );
            }
            other => panic!("{bad}: {other:?}"),
        }
    }
}

// --- the tree line (design 9.5) -------------------------------------------------------------------------------------

/// Ground of 1000 m whose real height (height scale 1) is `base + rise * y`.
fn northward(base: f32, rise: f32) -> Heightmap {
    let cell = 1000.0 / 256.0;
    let mut h = Vec::new();
    for row in 0..256 {
        for _ in 0..256 {
            h.push(base + rise * cell * row as f32);
        }
    }
    Heightmap {
        size: 256,
        cell_m: cell,
        h,
    }
}

fn forest_on(hm: Heightmap) -> Veg {
    let osm = OsmData::default();
    Veg::new(
        project(),
        Some(&forest_cover),
        osm,
        Surroundings::default(),
        hm,
    )
}

fn real_at(v: &Veg, o: &GeneratedObject) -> f64 {
    f64::from(v.hm.sample(o.x, o.y).height)
}

fn effective_at(v: &Veg, o: &GeneratedObject) -> f64 {
    effective_height_m(&v.hm, &v.p.scale, (o.x, o.y), Wander::of(&v.p))
}

#[test]
fn trees_get_smaller_and_sparser_towards_the_tree_line() {
    // 1560 m at y = 100 to 2040 m at y = 900
    let v = forest_on(northward(1500.0, 0.6));
    let objects = v.run(256.0, 0.0, 767.0, 999.0);
    let forest: Vec<_> = of(&objects, "forest");
    let slab = |y0: f64, y1: f64| -> Vec<&&GeneratedObject> {
        forest
            .iter()
            .filter(|o| within_box(o, 256.0, y0, 768.0, y1))
            .collect()
    };
    let (low, high) = (slab(120.0, 220.0), slab(780.0, 880.0));
    assert!(low.len() > 800, "{} trees low", low.len());
    assert!(
        (high.len() as f64) < 0.6 * low.len() as f64,
        "{} trees high against {} low",
        high.len(),
        low.len()
    );
    let mean_scale =
        |list: &[&&GeneratedObject]| list.iter().map(|o| o.scale).sum::<f64>() / list.len() as f64;
    assert!(
        mean_scale(&high) < mean_scale(&low) - 0.04,
        "{} against {}",
        mean_scale(&high),
        mean_scale(&low)
    );
    let big = |list: &[&&GeneratedObject]| {
        list.iter().filter(|o| v.tag(o).size == 3).count() as f64 / list.len() as f64
    };
    assert!(
        big(&high) < 0.5 * big(&low),
        "{} against {}",
        big(&high),
        big(&low)
    );
}

#[test]
fn above_the_tree_line_only_dwarf_pine_patches() {
    // 1900 m at y = 0 to 2800 m at y = 1000
    let v = forest_on(northward(1900.0, 0.9));
    // the two western columns up to y = 767, past the top of the belt
    let objects = v.run(0.0, 0.0, 511.0, 767.0);
    let belt = of(&objects, "dwarf_pine");
    assert!(belt.len() > 200, "{} plants in the belt", belt.len());
    // the forest stops at the line: nothing of it where no tree band can be picked
    for o in objects
        .iter()
        .filter(|o| !o.id.feature.starts_with("dwarf_pine"))
    {
        if v.tag(o).kind == ModelKind::Tree {
            assert!(
                effective_at(&v, o) < 2050.0 + 1e-6,
                "{} m",
                effective_at(&v, o)
            );
        }
    }
    // mostly low bushes, between 1950 and 2350 m effective; trees only in the lowest 100 m of the belt
    let is_pine = |o: &GeneratedObject| o.model.contains("pinussylvestris");
    let trees: Vec<_> = belt
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && !is_pine(o))
        .collect();
    assert!(trees.len() * 6 < belt.len(), "{} trees", trees.len());
    for o in &trees {
        assert!(effective_at(&v, o) < 2100.0, "{}", effective_at(&v, o));
        assert!(o.scale < 0.75, "small: {}", o.scale);
    }
    for o in &belt {
        let eff = effective_at(&v, o);
        assert!((1950.0..2350.0).contains(&eff), "{eff}");
        assert!(real_at(&v, o) < 2500.0);
    }
    // patches with open ground between them: of the 10 m cells of the belt's middle only some hold a plant
    let mut cells = std::collections::BTreeSet::new();
    for o in belt
        .iter()
        .filter(|o| o.x < 500.0 && (2100.0..2250.0).contains(&real_at(&v, o)))
    {
        cells.insert(((o.x / 10.0) as i32, (o.y / 10.0) as i32));
    }
    let (y0, y1) = ((2100.0 - 1900.0) / 0.9, (2250.0 - 1900.0) / 0.9);
    let total = 50.0 * (y1 - y0) / 10.0;
    let share = cells.len() as f64 / total;
    // (the patches hold 2.4 to 4.8 times the plants, so that hardly a cell of a patch is without one)
    assert!((0.15..0.9).contains(&share), "{share} of the cells");
}

#[test]
fn no_dwarf_pine_above_45_degrees() {
    // 2100 m, with a wall of about 61 degrees between x = 100 and x = 200
    let cell = 1000.0 / 256.0;
    let mut h = Vec::new();
    for _ in 0..256 {
        for col in 0..256 {
            let x = col as f32 * cell as f32;
            h.push(2100.0 + 1.8 * (x - 100.0).clamp(0.0, 100.0));
        }
    }
    let hm = Heightmap {
        size: 256,
        cell_m: cell as f32,
        h,
    };
    let v = forest_on(hm);
    let objects = corner(&v);
    let belt = of(&objects, "dwarf_pine");
    assert!(belt.len() > 100, "{} plants", belt.len());
    assert!(
        belt.iter()
            .all(|o| !within_box(o, 110.0, 0.0, 190.0, 1000.0)),
        "a plant on the wall"
    );
    assert!(belt.iter().any(|o| within_box(o, 0.0, 0.0, 100.0, 1000.0)));
}

/// The belt (its patches, thickets and small trees) puts nothing on a 125 m square of `class` in the
/// corner tile, though it grows around it there.
fn belt_keeps_off(class: SurfaceClass) {
    let mut v = forest_on(northward(2150.0, 0.0));
    let square = (20.0, 20.0, 145.0, 145.0);
    let count = |v: &Veg| {
        let objects = corner(v);
        let belt = of(&objects, "dwarf_pine");
        let thicket = belt
            .iter()
            .filter(|o| o.id.feature.starts_with("dwarf_pine/thicket"))
            .count();
        let inside = belt
            .iter()
            .filter(|o| within_box(o, square.0, square.1, square.2, square.3))
            .count();
        (inside, thicket, belt.len())
    };
    let (before, thickets, all) = count(&v);
    assert!(
        before > 20,
        "{before} belt plants on the square to start with"
    );
    assert!(thickets > 20, "{thickets} thicket plants in the tile");
    for col in 20..150 {
        for row in 20..150 {
            let i = v.surfaces.cell_index(col, row).unwrap();
            v.surfaces.set_class(i, class);
        }
    }
    let (inside, _, after) = count(&v);
    assert_eq!(inside, 0, "{inside} belt plants on {class:?}");
    assert!(
        after > all / 2,
        "the belt grows elsewhere: {after} of {all}"
    );
}

#[test]
fn the_default_cold_belt_grows_on_snow() {
    // the cold snow line (1200 m) is the top of the cold tree band: the whole boreal belt (1200 to 1350 m) lies above it
    let mut p = project();
    p.climate = Climate::Cold;
    let mut v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(1275.0, 0.0),
    );
    assert_eq!(Wander::of(&v.p).profile, TreeLineProfile::Boreal);
    for col in 0..1024 {
        for row in 0..1024 {
            let i = v.surfaces.cell_index(col, row).unwrap();
            v.surfaces.set_class(i, SurfaceClass::Snow);
        }
    }
    let objects = corner(&v);
    let belt = of(&objects, "dwarf_pine").len();
    assert!(belt > 100, "{belt} belt plants on snow");
}

macro_rules! belt_ground_tests {
    ($($name:ident: $class:ident),* $(,)?) => {
        $(#[test]
        fn $name() {
            belt_keeps_off(SurfaceClass::$class);
        })*
    };
}

belt_ground_tests! {
    the_belt_does_not_grow_on_snow: Snow,
    the_belt_does_not_grow_on_tarmac: Tarmac,
    the_belt_does_not_grow_on_settlement_ground: Settlement,
    the_belt_does_not_grow_on_a_water_bed: WaterBed,
    the_belt_does_not_grow_on_farmland: Farmland,
    the_belt_does_not_grow_on_sand: Sand,
    the_belt_does_not_grow_on_bare_soil: Soil,
    the_belt_does_not_grow_on_orchard_ground: Orchard,
}

#[test]
fn the_belt_grows_on_grass_meadow_scrub_and_forest_ground() {
    // one setup: each class replaces the one before on the same square of the corner tile
    let mut v = forest_on(northward(2150.0, 0.0));
    for class in [
        SurfaceClass::Grass,
        SurfaceClass::Meadow,
        SurfaceClass::Scrub,
        SurfaceClass::ForestConifer,
        SurfaceClass::ForestDeciduous,
    ] {
        for col in 20..150 {
            for row in 20..150 {
                let i = v.surfaces.cell_index(col, row).unwrap();
                v.surfaces.set_class(i, class);
            }
        }
        let objects = corner(&v);
        let inside = of(&objects, "dwarf_pine")
            .iter()
            .filter(|o| within_box(o, 20.0, 20.0, 145.0, 145.0))
            .count();
        assert!(inside > 20, "{inside} belt plants on {class:?}");
    }
}

#[test]
fn the_belt_grows_on_flat_rock_ground() {
    // above the grass line (2100 m) the ground of the alpine profile is rock, and real mountain pine (Latschen) grows
    // on it: flat rock holds the belt
    let mut v = forest_on(northward(2150.0, 0.0));
    for col in 20..150 {
        for row in 20..150 {
            let i = v.surfaces.cell_index(col, row).unwrap();
            v.surfaces.set_class(i, SurfaceClass::Rock);
        }
    }
    let objects = corner(&v);
    let inside = of(&objects, "dwarf_pine")
        .iter()
        .filter(|o| within_box(o, 20.0, 20.0, 145.0, 145.0))
        .count();
    assert!(inside > 20, "{inside} belt plants on flat rock");
}

/// The belt plants of `v` in the corner tile.
fn belt_count(v: &Veg) -> usize {
    of(&corner(v), "dwarf_pine").len()
}

#[test]
fn the_belt_does_not_grow_on_rock_steeper_than_35_degrees() {
    // 2150 m at y = 0, all of it rock, rising 0.577 m per metre: 30°, and the belt grows on that rock; 0.84 m per
    // metre is 40°, steeper than the 35° up to which rock still holds the belt and under the 45° the fills allow,
    // and it holds none
    let rock_belt = |rise: f32| -> Veg {
        let mut v = forest_on(northward(2150.0, rise));
        for col in 0..1024 {
            for row in 0..1024 {
                let i = v.surfaces.cell_index(col, row).unwrap();
                v.surfaces.set_class(i, SurfaceClass::Rock);
            }
        }
        v
    };
    let gentle = rock_belt(0.577);
    assert_eq!(gentle.surfaces.at(100.0, 100.0), SurfaceClass::Rock);
    let on_gentle = belt_count(&gentle);
    assert!(on_gentle > 20, "{on_gentle} belt plants on 30° rock");
    let steep = rock_belt(0.84);
    assert_eq!(steep.surfaces.at(100.0, 100.0), SurfaceClass::Rock);
    assert!(
        steep.hm.sample(100.0, 100.0).slope_deg() > 35.0,
        "{}°",
        steep.hm.sample(100.0, 100.0).slope_deg()
    );
    let on_steep = belt_count(&steep);
    assert_eq!(on_steep, 0, "{on_steep} belt plants on 40° rock");
    // the same 40° slope as grass holds the belt: the rock, not the slope, keeps it off
    let steep_grass = forest_on(northward(2150.0, 0.84));
    let on_steep_grass = belt_count(&steep_grass);
    assert!(
        on_steep_grass > 20,
        "{on_steep_grass} belt plants on 40° grass"
    );
}

/// The areas of the belt (the patches and the thickets) of the fills of `v`.
fn belt_areas(fills: &naves_core::vegetation::fills::Fills) -> Vec<&naves_core::fill::FillArea> {
    fills
        .areas
        .iter()
        .filter(|a| a.id.starts_with("dwarf_pine"))
        .collect()
}

#[test]
fn the_belt_is_drawn_only_in_tiles_that_can_reach_it() {
    // 1900 m at y = 0 to 2800 m at y = 1000 (tiles of 256 m, rows 0 to 3); the belt holds plants from 1950 to 2350 m
    // effective height, and the effective height is the real one within 140 m (60 wander, 80 aspect)
    let v = forest_on(northward(1900.0, 0.9));
    let fills = vegetation_fills(&v.input());
    let belt = belt_areas(&fills);
    assert_eq!(
        belt.len(),
        3,
        "the single trees, the patches and the thickets"
    );
    for area in &belt {
        let tiles = area.tiles.as_ref().unwrap();
        assert!(
            tiles
                .iter()
                .all(|t| (0..4).contains(&t.0) && (0..4).contains(&t.1))
        );
        // the south row cannot reach 1950 m (its highest ground is 1900 + 0.9 * 260 = 2134 m: it can); the tiles
        // that lie wholly above 2490 m real (2350 + 140) cannot hold a plant: row 3 starts at 768 m = 2591 m
        for x in 0..4 {
            assert!(tiles.contains(&(x, 0)), "row 0 at column {x}");
            assert!(tiles.contains(&(x, 2)), "row 2 at column {x}");
            assert!(
                !tiles.contains(&(x, 3)),
                "row 3 at column {x} lies above the belt"
            );
        }
    }
    // low ground: no tile reaches the belt, so the map has no belt areas at all
    let low = forest_on(northward(1000.0, 0.3));
    assert_eq!(
        belt_areas(&vegetation_fills(&low.input())),
        Vec::<&naves_core::fill::FillArea>::new()
    );
}

/// The belt's plants on `hm` are the same with the belt drawn in the tiles that can reach it as in every tile; the
/// number of the belt's plants in the tiles compared (two columns of four) and of the tiles it is drawn in.
fn belt_plants_and_tiles(p: Project, hm: Heightmap) -> (usize, usize) {
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        hm,
    );
    let input = v.input();
    let limited = vegetation_fills(&input);
    let tiles = belt_areas(&limited)
        .first()
        .and_then(|a| a.tiles.clone())
        .unwrap();
    // the same fills with the belt drawn in every tile
    let mut whole = limited.clone();
    for area in &mut whole.areas {
        if area.id.starts_with("dwarf_pine") {
            area.tiles = None;
        }
    }
    let key = |o: &GeneratedObject| {
        (
            o.id.clone(),
            o.model.clone(),
            o.x.to_bits(),
            o.y.to_bits(),
            o.scale.to_bits(),
            o.yaw.to_bits(),
        )
    };
    // compared over the two western columns: the ground of these maps changes from south to north only, so every
    // row, inside the limit and outside it, is there
    let asked: Vec<_> = (0..2).flat_map(|x| (0..4).map(move |y| (x, y))).collect();
    let a: Vec<_> = place_fills(&input, &limited, Some(&asked))
        .iter()
        .map(key)
        .collect();
    let b: Vec<_> = place_fills(&input, &whole, Some(&asked))
        .iter()
        .map(key)
        .collect();
    assert_eq!(a, b);
    let plants = a
        .iter()
        .filter(|k| k.0.feature.starts_with("dwarf_pine"))
        .count();
    (plants, tiles.len())
}

#[test]
fn limiting_the_belt_to_its_tiles_changes_no_plant() {
    // 1500 m at y = 0 to 2400 m at y = 1000: the southern rows cannot reach the belt
    let (plants, tiles) = belt_plants_and_tiles(project(), northward(1500.0, 0.9));
    assert!(plants > 300, "{plants} plants");
    assert!(tiles < 16, "{tiles} of 16 tiles");
    // flat ground 70 m under the belt: only where the noise lifts the effective height over 1950 m a plant grows, and
    // every tile keeps the belt that has one
    let (plants, tiles) = belt_plants_and_tiles(project(), northward(1930.0, 0.0));
    assert!(plants > 10, "{plants} plants");
    assert_eq!(tiles, 16);
    // the boreal profile (aspect 40 m): 600 m at y = 0 to 1500 m at y = 1000, the belt from 1200 to 1350 m
    let mut cold = project();
    cold.climate = Climate::Cold;
    let (plants, tiles) = belt_plants_and_tiles(cold, northward(600.0, 0.9));
    assert!(plants > 100, "{plants} plants");
    assert!(tiles < 16, "{tiles} of 16 tiles");
}

#[test]
fn the_tree_line_is_reproducible_and_tile_local() {
    let hm = northward(1500.0, 0.6);
    let a = forest_on(hm.clone());
    let run = |v: &Veg| v.run(0.0, 0.0, 255.0, 255.0);
    let key = |o: &GeneratedObject| {
        (
            o.id.clone(),
            o.model.clone(),
            o.x.to_bits(),
            o.y.to_bits(),
            o.scale.to_bits(),
        )
    };
    let first: Vec<_> = run(&a).iter().map(key).collect();
    assert!(first.len() > 500);
    assert_eq!(
        first,
        run(&forest_on(hm.clone()))
            .iter()
            .map(key)
            .collect::<Vec<_>>()
    );
    // an edit of the ground two tiles away changes nothing in the tile
    let mut far = hm.clone();
    for row in 160..256 {
        for col in 160..256 {
            far.h[row * 256 + col] += 300.0;
        }
    }
    let edited = forest_on(far);
    let near = |v: &Veg| -> Vec<_> {
        run(v)
            .iter()
            .filter(|o| within_box(o, 0.0, 0.0, 255.0, 255.0))
            .map(key)
            .collect()
    };
    assert_eq!(near(&a), near(&edited));
    // another seed plants other trees
    let mut p = project();
    p.vegetation.seed = 99;
    let other = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        hm,
    );
    assert_ne!(first, run(&other).iter().map(key).collect::<Vec<_>>());
}

#[test]
fn a_belt_of_bushes_has_small_pines_among_its_bushes() {
    // 2150 m everywhere: the middle of the belt
    let v = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&v);
    let belt = of(&objects, "dwarf_pine");
    let pines: Vec<_> = belt
        .iter()
        .filter(|o| o.model.contains("pinussylvestris"))
        .collect();
    let share = pines.len() as f64 / belt.len() as f64;
    assert!(
        (0.2..0.4).contains(&share),
        "{share} pines of {}",
        belt.len()
    );
    for o in &pines {
        assert_eq!(v.tag(o).kind, ModelKind::Tree);
        assert_eq!(v.tag(o).size, 1);
        assert!((0.99..1.01).contains(&o.scale), "scale {}", o.scale);
    }
    let bushes = belt
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Bush)
        .count();
    assert!(bushes * 2 > belt.len(), "{bushes} bushes of {}", belt.len());
}

#[test]
fn a_tree_of_the_belt_keeps_the_tree_distance_from_a_road() {
    // 2040 m: the lowest 100 m of the belt, where single trees stand between the patches; four roads, 7 m wide
    let kept = [40.0, 100.0, 160.0, 220.0]
        .iter()
        .map(|&y| KeptShape {
            kind: KeepKind::Road,
            outline: Outline::Strip {
                line: vec![(0.0, y), (1000.0, y)],
                half_m: 3.5,
            },
            trees_m: 3.0,
            bushes_m: 1.0,
            way: None,
            crown_air_m: None,
        })
        .collect();
    let v = Veg::new(
        project(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings {
            lines: Vec::new(),
            kept,
        },
        northward(2040.0, 0.0),
    );
    let objects = corner(&v);
    let belt = of(&objects, "dwarf_pine");
    let from_road = |o: &GeneratedObject| {
        [40.0_f64, 100.0, 160.0, 220.0]
            .iter()
            .map(|y| (o.y - y).abs())
            .fold(f64::MAX, f64::min)
    };
    let trees = belt.iter().filter(|o| v.tag(o).kind == ModelKind::Tree);
    // 3.5 m half width and 3 m for a tree
    let near: Vec<_> = trees.filter(|o| from_road(o) < 6.5 - 0.01).collect();
    assert!(near.is_empty(), "{} trees too near a road", near.len());
    // a bush may stand 1 m from the edge
    assert!(
        belt.iter()
            .any(|o| v.tag(o).kind == ModelKind::Bush && from_road(o) < 6.0),
        "no bush near a road"
    );
    assert!(belt.iter().any(|o| v.tag(o).kind == ModelKind::Tree));
}

// --- dense stands and a tree line per climate (design 9.6) ----------------------------------------------------------

/// Objects per square metre among those that `class` holds for, over the part of the box `class` holds for (a 5 m
/// grid of sample places measures the area).
fn per_m2(
    objects: &[&GeneratedObject],
    class: &dyn Fn((f64, f64)) -> bool,
    (x0, y0, x1, y1): (f64, f64, f64, f64),
) -> (f64, f64) {
    let mut cells = 0.0_f64;
    let mut at = (x0, y0);
    while at.1 < y1 {
        at.0 = x0;
        while at.0 < x1 {
            if class(at) {
                cells += 1.0;
            }
            at.0 += 5.0;
        }
        at.1 += 5.0;
    }
    let count = objects
        .iter()
        .filter(|o| within_box(o, x0, y0, x1, y1) && class((o.x, o.y)))
        .count();
    (count as f64 / (cells * 25.0).max(1.0), cells * 25.0)
}

/// The effective height at a place of `v`.
fn eff(v: &Veg, at: (f64, f64)) -> f64 {
    effective_height_m(&v.hm, &v.p.scale, at, Wander::of(&v.p))
}

/// Whether `at` lies in the last `thin_m` real metres below `top` and in the stand noise of the profile.
fn in_stand_zone(v: &Veg, top: f64, at: (f64, f64)) -> (bool, bool) {
    let data = Wander::of(&v.p).profile.data();
    let e = eff(v, at);
    let zone = (top - data.thin_over_m..top).contains(&e);
    (
        zone,
        in_dense_stand(v.p.vegetation.seed, &v.p.scale, data.stand_share, at),
    )
}

#[test]
fn dense_stands_keep_full_density_below_the_tree_line() {
    // 1560 m at y = 100 to 2040 m at y = 900; the tree line is at 2000 m
    let v = forest_on(northward(1500.0, 0.6));
    let objects = v.run(256.0, 100.0, 767.0, 767.0);
    let forest = of(&objects, "forest");
    let area = (256.0, 100.0, 768.0, 768.0);
    // the last stretch before the line, where the thinning is strong (50 to 150 m below it)
    let near_line = |at| (1850.0..1950.0).contains(&eff(&v, at));
    let stand = |at| near_line(at) && in_stand_zone(&v, 2000.0, at).1;
    let open = |at| near_line(at) && !in_stand_zone(&v, 2000.0, at).1;
    let (in_stands, stand_area) = per_m2(&forest, &stand, area);
    let (outside, open_area) = per_m2(&forest, &open, area);
    assert!(
        stand_area > 4000.0 && open_area > 8000.0,
        "{stand_area} {open_area}"
    );
    assert!(
        in_stands > 1.3 * outside,
        "{in_stands} per m2 in stands against {outside} outside"
    );
    // a stand keeps the band's density: about as dense as the forest well below the zone
    let low = |at| (1560.0..1700.0).contains(&eff(&v, at));
    let (below, _) = per_m2(&forest, &low, area);
    assert!(
        in_stands > 0.7 * below,
        "{in_stands} in stands, {below} below"
    );
}

#[test]
fn outside_stands_the_forest_still_thins() {
    let v = forest_on(northward(1500.0, 0.6));
    let objects = v.run(256.0, 100.0, 767.0, 767.0);
    let forest = of(&objects, "forest");
    let area = (256.0, 100.0, 768.0, 768.0);
    let open = |at| {
        let (zone, stand) = in_stand_zone(&v, 2000.0, at);
        zone && !stand && eff(&v, at) < 1960.0
    };
    let low = |at: (f64, f64)| (1560.0..1700.0).contains(&eff(&v, at)) && at.1 > 130.0;
    // the thinning is in the share of the places that keep a tree: the number of trees says nothing, as the small ones
    // near the line stand much closer
    let input = v.input();
    let share = |wanted: &dyn Fn((f64, f64)) -> bool| {
        let shares: Vec<f64> = (0..60_u32)
            .flat_map(|i| {
                (0..160_u32).map(move |j| (200.0 + f64::from(i) * 10.0, 100.0 + f64::from(j) * 5.0))
            })
            .filter(|&at| wanted(at))
            .map(|at| share_at(&input, "forest", at))
            .collect();
        assert!(shares.len() > 100, "{}", shares.len());
        shares.iter().sum::<f64>() / shares.len() as f64
    };
    let (thin, full) = (share(&open), share(&low));
    assert!(
        thin < 0.75 * full,
        "a share of {thin} in the open, {full} below"
    );
    // and there are still trees there
    assert!(per_m2(&forest, &open, area).0 > 0.0);
}

/// A project with one band of `fagus` and `picea` up to 1500 m and nothing above.
fn mixed_forest_project() -> Project {
    let mut p = project();
    p.vegetation.bands = vec![BandSetting {
        below_m: 1500.0,
        broadleaved: 0.5,
        density: 1.0,
        trees: BTreeMap::from([("fagus".to_owned(), 50.0), ("picea".to_owned(), 50.0)]),
        bushes: BTreeMap::new(),
    }];
    p
}

#[test]
fn a_stand_holds_conifers_only() {
    // 1000 m at y = 0 to 1600 m at y = 1000: the zone of the stands (1250 to 1500 m) lies at y = 420 to 830
    let v = Veg::new(
        mixed_forest_project(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(1000.0, 0.6),
    );
    let objects = v.run(256.0, 300.0, 767.0, 900.0);
    let forest = of(&objects, "forest");
    let (mut in_stands, mut elsewhere) = (Vec::new(), Vec::new());
    for o in forest.iter().filter(|o| v.tag(o).kind == ModelKind::Tree) {
        let (zone, stand) = in_stand_zone(&v, 1500.0, (o.x, o.y));
        if zone && stand {
            in_stands.push(*o);
        } else if zone {
            elsewhere.push(*o);
        }
    }
    assert!(in_stands.len() > 40, "{} trees in stands", in_stands.len());
    assert!(
        in_stands
            .iter()
            .all(|o| v.tag(o).leaf == Leaf::Needleleaved),
        "a broadleaved tree in a stand"
    );
    assert!(
        elsewhere.iter().any(|o| v.tag(o).leaf == Leaf::Broadleaved),
        "the open forest keeps its beech"
    );
}

/// A project with one band of the given trees up to `below_m`.
fn one_band(p: &mut Project, below_m: f64, broadleaved: f64, trees: &[(&str, f64)]) {
    p.vegetation.bands = vec![BandSetting {
        below_m,
        broadleaved,
        density: 1.0,
        trees: trees.iter().map(|(n, s)| ((*n).to_owned(), *s)).collect(),
        bushes: BTreeMap::new(),
    }];
}

/// The trees (of any fill) in the stand zone below `top`, in the stand noise: their number and their species.
fn stand_trees(v: &Veg, objects: &[GeneratedObject], top: f64) -> Vec<String> {
    objects
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .filter(|o| {
            let (zone, stand) = in_stand_zone(v, top, (o.x, o.y));
            zone && stand
        })
        .map(|o| v.tag(o).species.clone())
        .collect()
}

#[test]
fn a_cold_stand_never_replaces_a_band_without_spruce() {
    // a band of birch only: the boreal profile's spruce stands have no tree to stand of, so no spruce grows anywhere
    let mut p = project();
    p.climate = Climate::Cold;
    one_band(&mut p, 1200.0, 1.0, &[("betula", 100.0)]);
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(900.0, 0.5),
    );
    assert_eq!(v.stand_bands, [false]);
    let objects = v.run(256.0, 200.0, 767.0, 900.0);
    let in_zone = stand_trees(&v, &objects, 1200.0);
    assert!(
        in_zone.len() > 15,
        "{} trees where stands would be",
        in_zone.len()
    );
    let trees: Vec<_> = objects
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .map(|o| v.tag(o).species.clone())
        .collect();
    assert!(trees.len() > 300, "{} trees", trees.len());
    assert!(
        trees.iter().all(|s| s.starts_with("betula")),
        "a tree that is no birch: {:?}",
        trees.iter().find(|s| !s.starts_with("betula"))
    );
}

#[test]
fn an_alpine_stand_never_falls_through_to_a_conifer_the_band_lacks() {
    // a band of beech only: no needleleaved tree of the band, so the stands plant none and the forest thins as usual
    let mut p = project();
    one_band(&mut p, 1500.0, 1.0, &[("fagus", 100.0)]);
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(1000.0, 0.6),
    );
    assert_eq!(v.stand_bands, [false]);
    let objects = v.run(256.0, 300.0, 767.0, 900.0);
    assert!(
        objects
            .iter()
            .filter(|o| v.tag(o).kind == ModelKind::Tree)
            .all(|o| v.tag(o).leaf == Leaf::Broadleaved),
        "a conifer in a band of beech"
    );
    let in_zone = stand_trees(&v, &objects, 1500.0);
    assert!(
        in_zone.len() > 40,
        "{} trees where stands would be",
        in_zone.len()
    );
    // and the stand does not hold the density back there: the forest thins in the noise like everywhere else
    let input = v.input();
    let (mut marked, mut thinned) = (0, 0);
    for i in 0..70 {
        for j in 0..70 {
            let at = (200.0 + 10.0 * f64::from(i), 300.0 + 10.0 * f64::from(j));
            let (zone, stand) = in_stand_zone(&v, 1500.0, at);
            if zone && stand && (1380.0..1440.0).contains(&eff(&v, at)) {
                marked += 1;
                thinned += usize::from(share_at(&input, "forest", at) < 0.999);
            }
        }
    }
    assert!(marked > 30, "{marked} places in the stand noise");
    assert!(thinned * 2 > marked, "{thinned} of {marked} thinned");
}

#[test]
fn a_band_with_the_stand_species_keeps_its_stands() {
    let mut p = project();
    p.climate = Climate::Cold;
    one_band(&mut p, 1200.0, 0.5, &[("betula", 50.0), ("picea", 50.0)]);
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(900.0, 0.5),
    );
    assert_eq!(v.stand_bands, [true]);
}

#[test]
fn a_boreal_stand_holds_spruce_only() {
    let mut p = project();
    p.climate = Climate::Cold;
    // 1000 m at y = 0 to 1600 m at y = 1000; the boreal tree line is at 1200 m, stands in the last 150 m
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(900.0, 0.5),
    );
    assert_eq!(Wander::of(&v.p).profile, TreeLineProfile::Boreal);
    let objects = v.run(256.0, 200.0, 767.0, 900.0);
    let forest = of(&objects, "forest");
    let (mut spruce, mut other_in_stands, mut birch_elsewhere) = (0, 0, 0);
    for o in forest.iter().filter(|o| v.tag(o).kind == ModelKind::Tree) {
        let (zone, stand) = in_stand_zone(&v, 1200.0, (o.x, o.y));
        let species = &v.tag(o).species;
        if zone && stand {
            if species.starts_with("picea") {
                spruce += 1;
            } else {
                other_in_stands += 1;
            }
        } else if species.starts_with("betula") {
            birch_elsewhere += 1;
        }
    }
    assert!(spruce > 15, "{spruce} spruces in stands");
    assert_eq!(other_in_stands, 0);
    assert!(birch_elsewhere > 0, "birch grows outside the stands");
}

#[test]
fn a_dry_map_has_stands_on_north_slopes_only() {
    // the share of a forest place that a stand holds back from the thinning, where the stand noise marks it
    let held_back = |hm: Heightmap| -> (usize, usize) {
        let mut p = project();
        p.climate = Climate::Dry;
        let v = Veg::new(
            p,
            Some(&forest_cover),
            OsmData::default(),
            Surroundings::default(),
            hm,
        );
        assert_eq!(Wander::of(&v.p).profile, TreeLineProfile::Dry);
        let input = v.input();
        let (mut marked, mut full) = (0, 0);
        // (the forest's own share is below 1 within 18 m real of the shifted outline: places 24 m real or more
        // inside it only, design 9.9)
        for i in 0..70 {
            for j in 0..70 {
                let at = (200.0 + 10.0 * f64::from(i), 200.0 + 10.0 * f64::from(j));
                let (zone, stand) = in_stand_zone(&v, 1500.0, at);
                // (60 to 150 m below the line: nearer the transition may pick the belt, farther the thinning is mild)
                if zone
                    && stand
                    && (1350.0..1440.0).contains(&eff(&v, at))
                    && edge_real_m(&input, at) >= 24.0
                {
                    marked += 1;
                    // the whole share of the forest: not thinned
                    if share_at(&input, "forest", at) > 0.999 {
                        full += 1;
                    }
                }
            }
        }
        (marked, full)
    };
    // a slope that falls to the north faces north: the shady side carries stands on a dry map
    let (marked, full) = held_back(northward(1800.0, -0.5));
    assert!(marked > 60, "{marked} places in the stand noise");
    assert_eq!(
        full, marked,
        "every marked place on the shady side is a stand"
    );
    // the same slope turned round: the noise marks places, but no stand grows there
    let (marked, full) = held_back(northward(1000.0, 0.5));
    assert!(marked > 60, "{marked} places in the stand noise");
    assert_eq!(full, 0);
}

#[test]
fn stands_are_reproducible_and_tile_local() {
    // 1800 m at y = 0 to 1951 m at y = 255: the first tile lies in the zone of the stands
    let hm = northward(1800.0, 0.6);
    let key = |o: &GeneratedObject| {
        (
            o.id.clone(),
            o.model.clone(),
            o.x.to_bits(),
            o.y.to_bits(),
            o.scale.to_bits(),
        )
    };
    let run = |v: &Veg| -> Vec<_> {
        v.run(0.0, 0.0, 255.0, 255.0)
            .iter()
            .filter(|o| within_box(o, 0.0, 0.0, 255.0, 255.0))
            .map(key)
            .collect()
    };
    let a = forest_on(hm.clone());
    let first = run(&a);
    assert!(first.len() > 300, "{} plants", first.len());
    assert_eq!(first, run(&forest_on(hm.clone())));
    // ground two tiles away changes nothing in the tile
    let mut far = hm.clone();
    for row in 160..256 {
        for col in 160..256 {
            far.h[row * 256 + col] += 300.0;
        }
    }
    assert_eq!(first, run(&forest_on(far)));
    // the stands are the same noise at the same place, and another seed moves them
    let at = |i: i32| (f64::from(i) * 17.0 + 3.0, f64::from(i) * 9.0 + 4.0);
    let stands = |seed: u64| -> Vec<bool> {
        (0..400)
            .map(|i| in_dense_stand(seed, &a.p.scale, 0.25, at(i)))
            .collect()
    };
    assert_eq!(stands(0), stands(0));
    assert_ne!(stands(0), stands(5));
}

#[test]
fn the_belt_has_closed_thickets() {
    // 2150 m everywhere: the middle of the belt
    let v = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = v.run(0.0, 0.0, 1000.0, 1000.0);
    let belt = of(&objects, "dwarf_pine");
    let share = Wander::of(&v.p).profile.data();
    let seed = v.p.vegetation.seed;
    let stand = |at| in_dense_stand(seed, &v.p.scale, share.stand_share, at);
    let patch = |at| !stand(at) && in_dwarf_patch(seed, &v.p.scale, share.patch_cover, at);
    let area = (0.0, 0.0, 1000.0, 1000.0);
    let (thicket, thicket_area) = per_m2(&belt, &stand, area);
    let (patchy, patch_area) = per_m2(&belt, &patch, area);
    assert!(thicket_area > 100_000.0 && patch_area > 100_000.0);
    assert!(
        thicket > 1.2 * patchy,
        "{thicket} per m2 in thickets, {patchy} in patches"
    );
    // the plants of a thicket touch: closer than the 2.5 m of the belt
    let thicket_plants: Vec<_> = belt
        .iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine/thicket"))
        .collect();
    assert!(thicket_plants.len() > 1000, "{}", thicket_plants.len());
    let close = thicket_plants.iter().enumerate().any(|(i, a)| {
        thicket_plants[i + 1..]
            .iter()
            .take(200)
            .any(|b| (a.x - b.x).hypot(a.y - b.y) < 2.4)
    });
    assert!(close, "no two plants of a thicket within 2.4 m");
    // the patches keep their own spacing: less than half the belt's, for up to 4.8 times the plants
    let plain: Vec<_> = belt
        .iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine/patch"))
        .collect();
    assert!(plain.len() > 1000, "{}", plain.len());
    for (i, a) in plain.iter().enumerate().take(300) {
        for b in plain[i + 1..].iter().take(300) {
            assert!((a.x - b.x).hypot(a.y - b.y) >= 1.14 - 1e-6);
        }
    }
    // a belt without stands (a boreal one) has no thicket fill
    let mut p = project();
    p.climate = Climate::Cold;
    let cold = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(1300.0, 0.0),
    );
    let objects = cold.run(0.0, 0.0, 1000.0, 1000.0);
    assert!(of(&objects, "dwarf_pine").len() > 5);
    assert!(
        objects
            .iter()
            .all(|o| !o.id.feature.starts_with("dwarf_pine/thicket"))
    );
}

#[test]
fn the_default_alpine_belt_has_no_pinus_brutia() {
    let v = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&v);
    let belt = of(&objects, "dwarf_pine");
    assert!(belt.len() > 100, "{} plants in the belt", belt.len());
    // the maintainer's ruling of 2026-12-21: the lime green crowns of the Nasdara pine are out of the alpine belt
    for o in &belt {
        assert!(
            !o.model.to_lowercase().contains("brutia"),
            "{} in the belt",
            o.model
        );
    }
    // about 35 % small Scots pines, the rest are the spruce bushes
    let pines = belt
        .iter()
        .filter(|o| o.model.to_lowercase().contains("pinussylvestris"))
        .count();
    let share = pines as f64 / belt.len() as f64;
    assert!((0.3..0.4).contains(&share), "{share} of {}", belt.len());
    let bushes: Vec<_> = belt
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Bush)
        .collect();
    assert!(bushes.iter().any(|o| o.model.contains("piceaabies")));
    // a bush at the scale of any plant (larger in a thicket, design 9.7), not the small scale of the small pines
    for o in &bushes {
        let range = if o.id.feature.starts_with("dwarf_pine/thicket") {
            1.39..1.81
        } else {
            0.89..1.11
        };
        assert!(range.contains(&o.scale), "{}: scale {}", o.model, o.scale);
    }
}

#[test]
fn the_belt_does_not_need_the_nasdara_archive() {
    // one plant as the test compares it: the same list of these is the same belt
    let plant = |o: &GeneratedObject| (o.model.clone(), o.x, o.y, o.scale);
    let mut v = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let with = corner(&v);
    let before: Vec<_> = of(&with, "dwarf_pine").iter().map(|o| plant(o)).collect();
    assert!(before.len() > 100, "{} plants in the belt", before.len());
    // the tags of a game install without the archive have no model of Nasdara
    v.tags.retain(|name, _| !name.contains("plants_takistan"));
    let without = corner(&v);
    let after: Vec<_> = of(&without, "dwarf_pine")
        .iter()
        .map(|o| plant(o))
        .collect();
    assert_eq!(before.len(), after.len(), "the same plants in the belt");
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        assert_eq!(a, b, "plant {i} differs");
    }
}

#[test]
fn no_temperate_fill_picks_the_nasdara_pine() {
    // the Nasdara pine is tagged dry, so no fill of a temperate map holds it, the belt included
    let v = forest_on(northward(500.0, 0.0));
    let input = v.input();
    let all = presets(Climate::Temperate, &[]);
    for id in [
        "vineyard",
        "scrub",
        "corridor_scrub",
        "hedge",
        "undergrowth",
    ] {
        let preset = &all[id];
        let models: std::collections::BTreeSet<_> = (0..1000)
            .filter_map(|i| choose_model(&input, preset, (400.0, 400.0), f64::from(i) / 1000.0))
            .collect();
        assert!(models.len() > 1, "{id}: {models:?}");
        assert!(
            models.iter().all(|m| !m.to_lowercase().contains("brutia")),
            "{id}: {models:?}"
        );
    }
    // the belt, at a place in it
    let belt_on = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let input = belt_on.input();
    let preset = &presets(Climate::Temperate, &[])["dwarf_pine"];
    let models: std::collections::BTreeSet<_> = (0..1000)
        .filter_map(|i| choose_model(&input, preset, (400.0, 400.0), f64::from(i) / 1000.0))
        .collect();
    for name in ["b_piceaabies", "pinussylvestris"] {
        assert!(
            models.iter().any(|m| m.to_lowercase().contains(name)),
            "no {name}: not a place in a patch of the belt: {models:?}"
        );
    }
    assert!(
        models.iter().all(|m| !m.to_lowercase().contains("brutia")),
        "dwarf_pine: {models:?}"
    );
}

// --- scrub with altitude, conifer-only stands, thickets that close (design 9.7) ----------------------------------------

/// Scrub ground everywhere (`WorldCover` 20), on `hm`.
fn scrub_on(hm: Heightmap) -> Veg {
    Veg::new(
        project(),
        Some(&|_, _| 20),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

/// The bushes among `objects`.
fn bushes<'a>(v: &Veg, objects: &[&'a GeneratedObject]) -> Vec<&'a GeneratedObject> {
    objects
        .iter()
        .copied()
        .filter(|o| v.tag(o).kind == ModelKind::Bush)
        .collect()
}

/// The shrubs of the hedgerows of the lowlands.
const LOWLAND_SHRUBS: [&str; 5] = ["rosa", "sambucus", "prunus", "crataegus", "corylus"];

#[test]
fn scrub_above_the_broadleaved_bands_has_no_lowland_shrubs() {
    // 1500 m at y = 0 to 2000 m at y = 1000; from 1960 m real on no broadleaved band can be picked
    let v = scrub_on(northward(1500.0, 0.5)).without_belt_plants();
    // (the northern row of tiles: 1960 m real from y = 920 on)
    let objects = v.run(0.0, 768.0, 1000.0, 999.0);
    let scrub = of(&objects, "scrub");
    let high = |o: &&&GeneratedObject| real_at(&v, o) >= 1960.0;
    let plants: Vec<_> = bushes(&v, &scrub)
        .into_iter()
        .filter(|o| high(&o))
        .collect();
    assert!(plants.len() > 50, "{} bushes", plants.len());
    for o in &plants {
        let species = &v.tag(o).species;
        assert!(
            !LOWLAND_SHRUBS.iter().any(|s| species.starts_with(s)),
            "{} at {} m",
            o.model,
            real_at(&v, o)
        );
        // (the belt can be picked from 50 m below the line of the band, at the effective height)
        assert!(
            ["picea", "betula", "pinussylvestris"]
                .iter()
                .any(|s| species.starts_with(s)),
            "{} at {} m",
            o.model,
            real_at(&v, o)
        );
    }
    // the band of 800 to 1400 m (35 % broadleaved trees) keeps its shrubs
    let lowland = scrub_on(northward(1000.0, 0.3));
    let objects = corner(&lowland);
    let low = bushes(&lowland, &of(&objects, "scrub"));
    assert!(
        low.iter().any(|o| LOWLAND_SHRUBS
            .iter()
            .any(|s| lowland.tag(o).species.starts_with(s))),
        "the lowland band keeps the scrub bushes"
    );
}

#[test]
fn scrub_in_the_belt_takes_the_belt_plants() {
    // 2150 m everywhere: the middle of the belt
    let v = scrub_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&v);
    let scrub = of(&objects, "scrub");
    assert!(scrub.len() > 200, "{} scrub plants", scrub.len());
    let belt_species = ["picea", "betula", "pinussylvestris"];
    for o in &scrub {
        let species = &v.tag(o).species;
        assert!(
            belt_species.iter().any(|s| species.starts_with(s)),
            "{}",
            o.model
        );
    }
    // the same mix as the belt: no pine of the Nasdara archive there or here
    assert!(
        scrub
            .iter()
            .all(|o| !o.model.to_lowercase().contains("brutia"))
    );
    // no Kampfzone trees: the pines are not the small trees of the band below
    assert!(
        scrub
            .iter()
            .filter(|o| v.tag(o).kind == ModelKind::Tree)
            .all(|o| v.tag(o).species.starts_with("pinussylvestris"))
    );
}

#[test]
fn no_scrub_bush_above_the_last_band() {
    let v = scrub_on(northward(2600.0, 0.0));
    let objects = corner(&v);
    assert!(
        of(&objects, "scrub").is_empty(),
        "{} scrub plants above the belt",
        of(&objects, "scrub").len()
    );
    let input = v.input();
    let all = presets(Climate::Temperate, &[]);
    for i in 0..200 {
        let r = f64::from(i) / 200.0;
        assert_eq!(
            choose_model(&input, &all["scrub"], (500.0, 500.0), r),
            None,
            "r = {r}"
        );
        assert_eq!(
            choose_model(&input, &all["corridor_scrub"], (500.0, 500.0), r),
            None
        );
    }
}

#[test]
fn scrub_thins_towards_the_tree_line() {
    // 1560 m at y = 100 to 2040 m at y = 900; the tree line is at 2000 m
    let v = scrub_on(northward(1500.0, 0.6));
    let objects = v.run(256.0, 100.0, 767.0, 767.0);
    let scrub = of(&objects, "scrub");
    let area = (256.0, 100.0, 768.0, 768.0);
    let near_line = |at| (1900.0..1960.0).contains(&eff(&v, at));
    let low = |at| (1560.0..1700.0).contains(&eff(&v, at));
    let (thin, thin_area) = per_m2(&scrub, &near_line, area);
    let (full, full_area) = per_m2(&scrub, &low, area);
    assert!(thin_area > 5000.0 && full_area > 5000.0);
    assert!(
        thin < 0.7 * full,
        "{thin} per m2 near the line, {full} below"
    );
}

#[test]
fn a_stand_has_conifer_undergrowth_only() {
    // 1560 m at y = 100 to 2040 m at y = 900; the tree-line band's bushes are birch and spruce
    let v = forest_on(northward(1500.0, 0.6));
    let objects = v.run(256.0, 512.0, 767.0, 767.0);
    let (mut in_stands, mut elsewhere) = (Vec::new(), Vec::new());
    for name in ["undergrowth", "forest_edge"] {
        for o in bushes(&v, &of(&objects, name)) {
            if !(1850.0..1950.0).contains(&eff(&v, (o.x, o.y))) {
                continue;
            }
            let (zone, stand) = in_stand_zone(&v, 2000.0, (o.x, o.y));
            if zone && stand {
                in_stands.push(o);
            } else {
                elsewhere.push(o);
            }
        }
    }
    assert!(in_stands.len() > 20, "{} bushes in stands", in_stands.len());
    assert!(
        in_stands
            .iter()
            .all(|o| v.tag(o).leaf == Leaf::Needleleaved),
        "a broadleaved bush in a stand"
    );
    assert!(
        elsewhere.iter().any(|o| v.tag(o).leaf == Leaf::Broadleaved),
        "the open forest keeps its birch bushes"
    );
}

#[test]
fn belt_stand_plants_are_larger_and_closer() {
    let v = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&v);
    let belt = of(&objects, "dwarf_pine");
    let thicket: Vec<_> = bushes(
        &v,
        &belt
            .iter()
            .copied()
            .filter(|o| o.id.feature.starts_with("dwarf_pine/thicket"))
            .collect::<Vec<_>>(),
    );
    assert!(thicket.len() > 1000, "{} plants", thicket.len());
    for o in &thicket {
        assert!((1.4 - 1e-9..=1.8 + 1e-9).contains(&o.scale), "{}", o.scale);
    }
    let mean = thicket.iter().map(|o| o.scale).sum::<f64>() / thicket.len() as f64;
    assert!((1.5..1.7).contains(&mean), "mean scale {mean}");
    // closer than the 1.5 m of a hedge, not closer than the spacing of a stand
    let mut nearest = f64::INFINITY;
    for (i, a) in thicket.iter().enumerate() {
        for b in thicket[i + 1..].iter().take(300) {
            nearest = nearest.min((a.x - b.x).hypot(a.y - b.y));
        }
    }
    assert!((1.0..1.5).contains(&nearest), "nearest pair {nearest} m");
}

#[test]
fn outside_belt_stands_nothing_changes() {
    // the default presets keep their spacing and scale
    let all = presets(Climate::Temperate, &[]);
    assert!((all["dwarf_pine"].spacing_m - 2.5).abs() < 1e-9);
    assert_eq!(all["dwarf_pine"].scale, (0.9, 1.1));
    assert!((all["hedge"].spacing_m - 1.5).abs() < 1e-9);
    // the patches of the belt: scale 0.9 to 1.1 and a spacing of 2.5 m divided by the root of 4.8
    let v = forest_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&v);
    let patches: Vec<_> = of(&objects, "dwarf_pine")
        .into_iter()
        .filter(|o| {
            !o.id.feature.starts_with("dwarf_pine/thicket") && v.tag(o).kind == ModelKind::Bush
        })
        .collect();
    assert!(patches.len() > 500, "{} plants", patches.len());
    for o in &patches {
        assert!((0.9 - 1e-9..=1.1 + 1e-9).contains(&o.scale), "{}", o.scale);
    }
    for (i, a) in patches.iter().enumerate().take(300) {
        for b in patches[i + 1..].iter().take(300) {
            assert!((a.x - b.x).hypot(a.y - b.y) >= 1.14 - 1e-6);
        }
    }
}

#[test]
fn scrub_trees_come_from_the_band_at_the_place() {
    // 1500 m at y = 0 to 2000 m at y = 1000; from 1960 m real no broadleaved band can be picked
    let v = scrub_on(northward(1500.0, 0.5));
    // (the northern row of tiles: 1960 m real from y = 920 on)
    let objects = v.run(0.0, 768.0, 1000.0, 999.0);
    let high: Vec<_> = of(&objects, "scrub")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && real_at(&v, o) >= 1960.0)
        .collect();
    assert!(high.len() > 5, "{} scrub trees", high.len());
    for o in &high {
        assert_eq!(
            v.tag(o).leaf,
            Leaf::Needleleaved,
            "{} at {} m",
            o.model,
            real_at(&v, o)
        );
    }
    // a band with broadleaved trees gives its own species, weighted by their shares
    let lowland = scrub_on(northward(900.0, 0.3));
    let objects = corner(&lowland);
    assert!(of(&objects, "scrub").iter().any(
        |o| lowland.tag(o).kind == ModelKind::Tree && lowland.tag(o).leaf == Leaf::Broadleaved
    ));
}

#[test]
fn the_small_pines_of_belt_scrub_have_the_scale_of_the_belt() {
    let v = scrub_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&v);
    let pines: Vec<_> = of(&objects, "scrub")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .collect();
    assert!(pines.len() > 20, "{} pines", pines.len());
    for o in &pines {
        assert!((0.99..1.01).contains(&o.scale), "scale {}", o.scale);
    }
}

// --- review fixes: mapped trees, parks in gaps, thicket scale, tile locality ----------------------------------------

#[test]
fn a_mapped_tree_is_not_planted_in_a_belt_of_bushes() {
    let nodes = |p: &Project| {
        let mut osm = Osm::new(p);
        for i in 0..8 {
            osm.node(
                30.0 + 28.0 * f64::from(i),
                100.0,
                &[("natural", "tree"), ("species", "Picea abies")],
            );
        }
        osm.data
    };
    // 2250 m is the middle of the belt, above its Kampfzone whatever the noise says: no species makes a tree grow there
    let p = project();
    let v = Veg::new(
        p.clone(),
        None,
        nodes(&p),
        Surroundings::default(),
        northward(2250.0, 0.0),
    );
    let objects = corner(&v);
    assert_eq!(of(&objects, "single_tree").len(), 0);
    // the same trees stand in the forest
    let low = Veg::new(
        p.clone(),
        None,
        nodes(&p),
        Surroundings::default(),
        northward(1500.0, 0.0),
    );
    let objects = corner(&low);
    assert_eq!(of(&objects, "single_tree").len(), 8);
}

#[test]
fn a_mapped_tree_in_the_kampfzone_keeps_the_scale_of_the_tree_line() {
    // 2040 m: the lowest 100 m of the belt and the top of the last tree band
    let p = project();
    let mut osm = Osm::new(&p);
    for i in 0..60 {
        osm.node(
            8.0 + 4.0 * f64::from(i),
            100.0,
            &[("natural", "tree"), ("species", "Picea abies")],
        );
    }
    let v = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        northward(2040.0, 0.0),
    );
    let objects = corner(&v);
    let trees = of(&objects, "single_tree");
    assert!(trees.len() > 10, "{} trees", trees.len());
    // some of them stand at a height where the belt can be picked
    assert!(
        trees
            .iter()
            .filter(|o| effective_at(&v, o) >= 2010.0)
            .count()
            > 3
    );
    // the scale of a tree 0 m under the line is 0.8 of 0.9 to 1.1; the belt's small pines have 0.6 of it
    for o in &trees {
        assert!(
            o.scale > 0.7,
            "scale {} at {} m",
            o.scale,
            effective_at(&v, o)
        );
    }
}

#[test]
fn parks_and_tree_groups_keep_their_trees_in_the_gaps_of_the_thinning_forest() {
    // 1700 m at y = 0 to 2600 m at y = 1000; the slope faces south, so the effective height is the real one plus
    // about 80 m: from 2000 m effective (y = 200 m) the forest has its lowest density, and nothing at all in the gaps
    // of the clump noise
    let v = forest_on(northward(1700.0, 0.9));
    let input = v.input();
    let park = project_presets(&v.p).remove("park").unwrap();
    let (mut gaps, mut empty) = (0, 0);
    for i in 0..160 {
        for j in 0..60 {
            let at = (100.0 + 5.0 * f64::from(i), 180.0 + 2.5 * f64::from(j));
            // a gap of the forest below the tree line: the forest has no tree there, the band has trees
            if v.forest.share(at) > 0.99
                && share_at(&input, "forest", at) == 0.0
                && v.forest.edge_distance_m(at) > 40.0
                && choose_model(&input, &park, at, 0.5).is_some()
            {
                gaps += 1;
                for preset in ["park", "tree_group"] {
                    empty += usize::from(share_at(&input, preset, at) < 1.0);
                }
            }
        }
    }
    assert!(gaps > 10, "{gaps} gaps");
    assert_eq!(empty, 0, "{empty} of {gaps} gaps have no park or group");
}

#[test]
fn the_thicket_honours_a_fill_scale() {
    let thicket_scale = |p: &Project| {
        let v = Veg::new(
            p.clone(),
            None,
            OsmData::default(),
            Surroundings::default(),
            northward(2150.0, 0.0),
        )
        .without_belt_plants();
        let fills = vegetation_fills(&v.input());
        fills.extra_presets["dwarf_pine/thicket"].scale
    };
    let (lo, hi) = thicket_scale(&project());
    assert!(
        (lo - 1.4).abs() < 1e-9 && (hi - 1.8).abs() < 1e-9,
        "{lo} {hi}"
    );
    let mut p = project();
    p.fills.push(FillSetting {
        id: "dwarf_pine".into(),
        form: FillForm::Bush,
        spacing_m: 2.5,
        density_per_ha: 400.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.45, 0.55),
        tilt_deg: 8.0,
        models: BTreeMap::new(),
    });
    // half the scale of the patch plants, half the scale of the thicket's: the same proportion
    let (lo, hi) = thicket_scale(&p);
    assert!(
        (lo - 0.7).abs() < 1e-9 && (hi - 0.9).abs() < 1e-9,
        "{lo} {hi}"
    );
}

/// An object of [`assert_tile_local`]: id, model and the bits of x, y, scale and yaw.
type ObjectKey = (ObjectId, String, u64, u64, u64, u64);

/// The plants of `names` in the tile (0, 0) of `make(hm)` are the same in a run of that tile, a run of it with its three
/// neighbours,
/// a second run and a run with the ground changed far from it (the rows and columns from 160 raised by `rise` m), and
/// there are more than `min` of them. Returns them.
fn assert_tile_local(
    make: &dyn Fn(Heightmap) -> Veg,
    hm: &Heightmap,
    rise: f32,
    names: &[&str],
    min: usize,
) -> Vec<ObjectKey> {
    let key = |o: &GeneratedObject| {
        (
            o.id.clone(),
            o.model.clone(),
            o.x.to_bits(),
            o.y.to_bits(),
            o.scale.to_bits(),
            o.yaw.to_bits(),
        )
    };
    let in_tile = |v: &Veg, neighbours: bool| -> Vec<_> {
        let objects = if neighbours {
            v.run(0.0, 0.0, 511.0, 511.0)
        } else {
            v.run(0.0, 0.0, 255.0, 255.0)
        };
        names
            .iter()
            .flat_map(|n| of(&objects, n))
            .filter(|o| within_box(o, 0.0, 0.0, 255.0, 255.0))
            .map(key)
            .collect()
    };
    let a = make(hm.clone());
    let first = in_tile(&a, false);
    assert!(first.len() > min, "{} plants in the tile", first.len());
    assert_eq!(
        first,
        in_tile(&a, true),
        "the tile alone and with its neighbours"
    );
    assert_eq!(first, in_tile(&make(hm.clone()), false), "a second run");
    let mut far = hm.clone();
    for row in 160..256 {
        for col in 160..256 {
            far.h[row * 256 + col] += rise;
        }
    }
    assert_eq!(first, in_tile(&make(far), false), "the ground far away");
    first
}

#[test]
fn the_belt_and_its_thickets_are_tile_local() {
    // the belt (2000 to 2300 m) and its closed thickets: a map at 2150 m
    let hm = northward(2150.0, 0.0);
    let plants = assert_tile_local(&forest_on, &hm, 60.0, &["dwarf_pine"], 100);
    // the thickets are among them
    let thickets = plants
        .iter()
        .filter(|k| k.0.feature.starts_with("dwarf_pine/thicket"))
        .count();
    assert!(thickets > 30, "{thickets} thicket plants");
}

#[test]
fn scrub_is_tile_local() {
    // scrub at the foot of the belt and in the thinning forest below it, and in the belt
    for base in [1900.0, 2150.0] {
        assert_tile_local(&scrub_on, &northward(base, 0.0), 60.0, &["scrub"], 100);
    }
}

// --- density that varies across the map (design 9.8) ------------------------------------------------------------------

fn varied(variation: f64) -> Project {
    let mut p = project();
    p.vegetation.density_variation = variation;
    p
}

fn forest_with(p: Project, hm: Heightmap) -> Veg {
    Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

/// An object as a comparable value.
fn key_of(o: &GeneratedObject) -> (String, String, u64, u64, u64) {
    (
        format!("{:?}", o.id),
        o.model.clone(),
        o.x.to_bits(),
        o.y.to_bits(),
        o.scale.to_bits(),
    )
}

#[test]
fn varied_density_is_tile_local() {
    // the density noise is a function of place and seed: a tile is the same alone, beside its neighbours and with the
    // ground changed far away, for the forest below the belt, the belt and the scrub
    let forest_varied = |hm: Heightmap| forest_with(varied(0.5), hm);
    let scrub_varied = |hm: Heightmap| {
        Veg::new(
            varied(0.5),
            Some(&|_, _| 20),
            OsmData::default(),
            Surroundings::default(),
            hm,
        )
    };
    assert_tile_local(
        &forest_varied,
        &northward(1500.0, 0.0),
        60.0,
        &["forest"],
        100,
    );
    assert_tile_local(
        &forest_varied,
        &northward(2150.0, 0.0),
        60.0,
        &["dwarf_pine"],
        50,
    );
    assert_tile_local(
        &scrub_varied,
        &northward(1900.0, 0.0),
        60.0,
        &["scrub"],
        100,
    );
}

/// The forest's trees per 100 m square (200 m real) of the squares between 150 m and 850 m, on flat ground.
fn forest_counts(v: &Veg) -> Vec<usize> {
    let objects = v.run(100.0, 100.0, 900.0, 900.0);
    let forest = of(&objects, "forest");
    let mut counts = Vec::new();
    for i in 0..7 {
        for j in 0..7 {
            let (x0, y0) = (150.0 + 100.0 * f64::from(i), 150.0 + 100.0 * f64::from(j));
            counts.push(
                forest
                    .iter()
                    .filter(|o| within_box(o, x0, y0, x0 + 100.0, y0 + 100.0))
                    .count(),
            );
        }
    }
    counts
}

#[test]
fn density_variation_zero_gives_every_stand_the_closest_k() {
    // design 9.9: `k` is 0.65 everywhere at a variation of 0, and looser stands appear with it
    let nearest_ratio = |v: &Veg| -> f64 {
        let objects = v.run(300.0, 300.0, 556.0, 556.0);
        let trees: Vec<_> = forest_trees(&objects, 300.0, 556.0);
        let mut ratio = f64::INFINITY;
        for (i, a) in trees.iter().enumerate() {
            for b in trees.iter().skip(i + 1) {
                let d = (a.x - b.x).hypot(a.y - b.y);
                ratio = ratio.min(d / (crown_of(v, a) + crown_of(v, b)));
            }
        }
        ratio
    };
    let closest = forest_with(varied(0.0), flat_sized(1000.0));
    // (the least distance of 3 m only widens the pairs of small crowns; a k that is too large keeps more)
    let nearest = nearest_ratio(&closest);
    assert!(
        (0.65 - 1.0e-9..=0.65 * 1.15).contains(&nearest),
        "the nearest pair keeps {nearest} of its crowns"
    );
    let count = |v: &Veg| forest_trees(&v.run(256.0, 256.0, 767.0, 767.0), 256.0, 768.0).len();
    let loose = forest_with(varied(1.0), flat_sized(1000.0));
    let (all, some) = (count(&closest), count(&loose));
    assert!(
        some < all,
        "{some} trees with a variation of 1, {all} with 0"
    );
}

#[test]
fn forest_density_varies_between_loose_and_closed() {
    let uniform = forest_counts(&forest_with(varied(0.0), flat_sized(1000.0)));
    let varying = forest_counts(&forest_with(varied(0.5), flat_sized(1000.0)));
    let (lo, hi) = (
        *varying.iter().min().unwrap() as f64,
        *varying.iter().max().unwrap() as f64,
    );
    assert!(lo > 0.0 && hi >= 1.6 * lo, "{lo} to {hi} trees per square");
    assert!(
        varying.iter().zip(&uniform).all(|(v, u)| v <= u),
        "no square is denser than the uniform density"
    );
}

#[test]
fn the_density_noise_depends_on_place_and_seed_only() {
    let hm = northward(1500.0, 0.6);
    let run = |v: &Veg| -> Vec<_> {
        v.run(0.0, 0.0, 255.0, 255.0)
            .iter()
            .filter(|o| within_box(o, 0.0, 0.0, 255.0, 255.0))
            .map(key_of)
            .collect()
    };
    let near = run(&forest_with(varied(0.5), hm.clone()));
    assert!(near.len() > 300, "{} plants", near.len());
    let mut far = hm.clone();
    for row in 160..256 {
        for col in 160..256 {
            far.h[row * 256 + col] += 300.0;
        }
    }
    assert_eq!(near, run(&forest_with(varied(0.5), far)));
    let mut other = varied(0.5);
    other.vegetation.seed = 99;
    assert_ne!(near, run(&forest_with(other, hm)));
}

#[test]
fn stands_and_belt_thickets_keep_their_full_density() {
    // a stand: the same trees with and without the variation
    let hm = northward(1500.0, 0.6);
    let (a, b) = (
        forest_with(varied(0.0), hm.clone()),
        forest_with(varied(0.5), hm),
    );
    // (the two middle rows of tiles: the stand zone, 1850 to 1950 m effective, lies in them)
    let area = (0.0, 256.0, 1000.0, 767.0);
    let (all, some) = (
        a.run(area.0, area.1, area.2, area.3),
        b.run(area.0, area.1, area.2, area.3),
    );
    let in_stand = |o: &&GeneratedObject| {
        let at = (o.x, o.y);
        (1850.0..1950.0).contains(&eff(&a, at)) && in_stand_zone(&a, 2000.0, at).1
    };
    let full: Vec<_> = of(&all, "forest").into_iter().filter(in_stand).collect();
    let kept: Vec<_> = of(&some, "forest").into_iter().filter(in_stand).collect();
    assert!(full.len() > 100, "{} trees in stands", full.len());
    // design 9.9: a stand grows at the closest k whatever the variation; the trees around it keep their own k, so
    // the single trees at its border move, and the count stays
    let ratio = kept.len() as f64 / full.len() as f64;
    assert!(
        (0.9..=1.1).contains(&ratio),
        "{} trees in stands against {}",
        kept.len(),
        full.len()
    );
    // the thickets of the belt
    let belt = |variation: f64| {
        let v = forest_with(varied(variation), northward(2150.0, 0.0));
        let objects = corner(&v);
        let thicket: Vec<_> = of(&objects, "dwarf_pine")
            .into_iter()
            .filter(|o| o.id.feature.starts_with("dwarf_pine/thicket"))
            .map(key_of)
            .collect();
        thicket
    };
    let thicket = belt(0.0);
    assert!(thicket.len() > 20, "{} thicket plants", thicket.len());
    assert_eq!(thicket, belt(0.5));
}

#[test]
fn rows_lines_single_trees_parks_orchards_are_not_varied() {
    let build = |variation: f64| {
        let p = varied(variation);
        let mut osm = Osm::new(&p);
        osm.rect(10, &[("landuse", "orchard")], 200.0, 300.0, 320.0, 348.0);
        osm.rect(11, &[("landuse", "vineyard")], 400.0, 300.0, 480.0, 348.0);
        osm.rect(20, &[("leisure", "park")], 100.0, 100.0, 220.0, 220.0);
        osm.way(
            12,
            &[("barrier", "hedge")],
            &[(300.0, 600.0), (460.0, 600.0)],
            false,
        );
        osm.way(
            13,
            &[("natural", "tree_row")],
            &[(100.0, 700.0), (360.0, 700.0)],
            false,
        );
        osm.node(500.0, 800.0, &[("natural", "tree")]);
        let v = Veg::new(
            p,
            None,
            osm.data,
            Surroundings::default(),
            flat_sized(1000.0),
        );
        v.run(0.0, 0.0, 1000.0, 1000.0)
            .iter()
            .map(key_of)
            .collect::<Vec<_>>()
    };
    let plain = build(0.0);
    assert!(plain.len() > 200, "{} plants", plain.len());
    assert_eq!(plain, build(0.5));
}

// --- design 9.8: sunk dwarf pines ---------------------------------------------------------------------------------

fn sinking(sink: f64, scale: Option<(f64, f64)>) -> Project {
    let mut p = project();
    p.vegetation.belt_pine_sink_m = (sink, sink);
    p.vegetation.belt_pine_scale = scale.unwrap_or(BELT_PINE_SCALE_DEFAULT);
    p
}

/// The belt of the project `p` with the game's plants, the stand-ins for the dwarf pine.
fn belt_with(p: Project) -> Veg {
    Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(2150.0, 0.0),
    )
    .without_belt_plants()
}

const BELT_PINE_SCALE_DEFAULT: (f64, f64) = (1.0, 1.0);

/// The small Scots pines among `objects`.
fn small_pines<'a>(v: &Veg, objects: &'a [GeneratedObject]) -> Vec<&'a GeneratedObject> {
    objects
        .iter()
        .filter(|o| {
            let t = v.tag(o);
            t.species == "pinussylvestris" && t.size == 1 && t.kind == ModelKind::Tree
        })
        .collect()
}

#[test]
fn belt_pines_sink_by_the_set_depth() {
    use naves_core::vegetation::fills::belt_pine_sink_m;
    let v = belt_with(sinking(2.5, None));
    let objects = corner(&v);
    let pines = small_pines(&v, &objects);
    assert!(pines.len() > 20, "{} pines", pines.len());
    for o in &pines {
        assert!((belt_pine_sink_m(&v.input(), o) - 2.5).abs() < 1e-12);
    }
}

#[test]
fn belt_pines_take_the_set_scale() {
    let v = belt_with(sinking(0.0, Some((0.7, 0.7))));
    let objects = corner(&v);
    let pines = small_pines(&v, &objects);
    assert!(pines.len() > 20, "{} pines", pines.len());
    for o in &pines {
        assert!((o.scale - 0.7).abs() < 1e-9, "scale {}", o.scale);
    }
    let v = belt_with(sinking(0.0, Some((0.5, 0.9))));
    let objects = corner(&v);
    let scales: Vec<f64> = small_pines(&v, &objects).iter().map(|o| o.scale).collect();
    assert!(scales.iter().all(|s| (0.5 - 1e-9..=0.9 + 1e-9).contains(s)));
    assert!(scales.iter().any(|s| *s < 0.6) && scales.iter().any(|s| *s > 0.8));
}

#[test]
fn other_plants_are_not_sunk() {
    use naves_core::vegetation::fills::belt_pine_sink_m;
    // the belt's bushes keep their scale and stand on the ground
    let v = belt_with(sinking(5.0, Some((0.7, 0.7))));
    let objects = corner(&v);
    let plain = corner(&belt_with(project()));
    let bushes = |v: &Veg, o: &[GeneratedObject]| -> Vec<f64> {
        o.iter()
            .filter(|o| v.tag(o).kind == ModelKind::Bush)
            .map(|o| o.scale)
            .collect()
    };
    assert!(bushes(&v, &objects).len() > 500);
    assert_eq!(bushes(&v, &objects), bushes(&v, &plain));
    for o in objects.iter().filter(|o| v.tag(o).kind == ModelKind::Bush) {
        assert!(belt_pine_sink_m(&v.input(), o).abs() < 1e-12);
    }
    // the forest below the line keeps its pines at the ground, whatever the settings
    let low = belt_with(sinking(5.0, Some((0.7, 0.7))));
    let low = Veg::new(
        low.p.clone(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(500.0, 0.0),
    );
    let objects = corner(&low);
    assert!(objects.len() > 500);
    for o in &objects {
        assert!(belt_pine_sink_m(&low.input(), o).abs() < 1e-12);
    }
    let plain_low = corner(&Veg::new(
        project(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(500.0, 0.0),
    ));
    assert_eq!(objects, plain_low);
}

#[test]
fn a_zero_sink_changes_nothing() {
    use naves_core::vegetation::fills::belt_pine_sink_m;
    let v = belt_with(sinking(0.0, None));
    assert_eq!(v.p.vegetation.belt_pine_scale, (1.0, 1.0));
    let objects = corner(&v);
    assert!(objects.len() > 1000);
    for o in &objects {
        assert!(belt_pine_sink_m(&v.input(), o).abs() < 1e-12);
    }
}

#[test]
fn an_edited_pine_is_sunk_by_where_it_stands() {
    use naves_core::vegetation::fills::belt_pine_sink_for;
    const PINE: &str = "dz\\plants\\tree\\t_pinussylvestris_1f.p3d";
    const TALL: &str = "dz\\plants\\tree\\t_pinussylvestris_3f.p3d";
    let sink = |v: &Veg, model: &str| belt_pine_sink_for(&v.input(), model, (500.0, 500.0));
    let in_belt = belt_with(sinking(1.5, None));
    let below = Veg::new(
        in_belt.p.clone(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(500.0, 0.0),
    );
    // a size-1 Scots pine standing in the belt is sunk, one standing anywhere else is not
    assert!((sink(&in_belt, PINE) - 1.5).abs() < 1e-12);
    assert!(sink(&below, PINE).abs() < 1e-12);
    // a taller pine is never sunk
    assert!(sink(&in_belt, TALL).abs() < 1e-12);
}

// --- design 9.8, the pick: 1f at full size, sunk 2.5 to 2.9 m -----------------------------------------------------

#[test]
fn belt_pines_sink_between_the_two_depths() {
    use naves_core::vegetation::fills::{belt_pine_sink_for, belt_pine_sink_m};
    const PINE: &str = "dz\\plants\\tree\\t_pinussylvestris_1f.p3d";
    let v = belt_with(project());
    assert_eq!(v.p.vegetation.belt_pine_sink_m, (2.5, 2.9));
    let objects = v.run(0.0, 0.0, 511.0, 255.0);
    let pines = small_pines(&v, &objects);
    assert!(pines.len() > 100, "{} pines", pines.len());
    let depths: Vec<f64> = pines
        .iter()
        .map(|o| belt_pine_sink_m(&v.input(), o))
        .collect();
    assert!(depths.iter().all(|d| (2.5..=2.9).contains(d)));
    let (lo, hi) = depths
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), d| (a.min(*d), b.max(*d)));
    assert!(
        hi - lo >= 0.8 * 0.4,
        "the depths spread over {lo} to {hi} only"
    );
    // the same in a second run, and tile-local: the second of the two tiles alone gives the depths of the same plants
    let again = v.run(0.0, 0.0, 511.0, 255.0);
    assert_eq!(objects, again);
    let tile = v.run(256.0, 0.0, 300.0, 44.0);
    let alone = small_pines(&v, &tile);
    assert!(alone.len() > 20, "{} pines in the tile alone", alone.len());
    for o in alone {
        let same = objects
            .iter()
            .find(|q| q.id == o.id)
            .expect("the plant is in the larger run");
        assert!(
            (belt_pine_sink_m(&v.input(), o) - belt_pine_sink_m(&v.input(), same)).abs() < 1e-12
        );
    }
    // another seed gives other depths at one fixed place
    let mut p = project();
    p.vegetation.seed = 99;
    let other = belt_with(p);
    let depth = |v: &Veg| {
        (0..20)
            .map(|i| belt_pine_sink_for(&v.input(), PINE, (300.0 + f64::from(i), 400.0)))
            .collect::<Vec<_>>()
    };
    assert_ne!(depth(&v), depth(&other));
}

#[test]
fn an_edited_pine_gets_the_depth_of_its_place() {
    use naves_core::vegetation::fills::{belt_pine_sink_for, belt_pine_sink_m};
    const PINE: &str = "dz\\plants\\tree\\t_pinussylvestris_1f.p3d";
    let v = belt_with(project());
    let objects = corner(&v);
    let pines = small_pines(&v, &objects);
    assert!(pines.len() > 100);
    for o in pines.iter().take(200) {
        let generated = belt_pine_sink_m(&v.input(), o);
        // the edit path knows the plant by its model and place, which an export round trip changes by float noise
        let edited = belt_pine_sink_for(&v.input(), PINE, (o.x + 1e-9, o.y - 1e-9));
        assert!((generated - edited).abs() < 1e-12, "{generated} {edited}");
    }
    // a pine somewhere else is deeper or shallower than its neighbour 1 m away at least sometimes
    let depth = |x: f64| belt_pine_sink_for(&v.input(), PINE, (x, 500.0));
    assert!((0..50).any(|i| (depth(f64::from(i)) - depth(f64::from(i) + 1.0)).abs() > 1e-6));
}

#[test]
fn the_belt_has_1f_pines_only() {
    use naves_core::vegetation::fills::belt_pine_sink_for;
    use naves_core::vegetation::tags::Stand;
    let v = belt_with(project());
    let objects = corner(&v);
    let belt: Vec<&GeneratedObject> = small_pines(&v, &objects)
        .into_iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine"))
        .collect();
    assert!(belt.len() > 50, "{} belt pines", belt.len());
    assert!(
        belt.iter().all(|o| v.tag(o).stand == Stand::Forest),
        "a belt pine is not a forest model"
    );
    // the small trees of scrub in the belt
    let scrub = scrub_on(northward(2150.0, 0.0)).without_belt_plants();
    let objects = corner(&scrub);
    let pines = small_pines(&scrub, &objects);
    assert!(pines.len() > 20, "{} scrub pines", pines.len());
    assert!(pines.iter().all(|o| scrub.tag(o).stand == Stand::Forest));
    // a mapped Scots pine in the Kampfzone (the lowest 100 m of the belt), and the other single trees there
    let p = project();
    let mut osm = Osm::new(&p);
    for i in 0..60 {
        osm.node(
            8.0 + 4.0 * f64::from(i),
            100.0,
            &[("natural", "tree"), ("species", "Pinus sylvestris")],
        );
    }
    let kampf = Veg::new(
        p,
        None,
        osm.data,
        Surroundings::default(),
        northward(2040.0, 0.0),
    );
    let objects = corner(&kampf);
    let pines: Vec<_> = small_pines(&kampf, &objects)
        .into_iter()
        .filter(|o| belt_pine_sink_for(&kampf.input(), &o.model, (o.x, o.y)) > 0.0)
        .collect();
    assert!(!pines.is_empty(), "no small Scots pine in the Kampfzone");
    assert!(
        pines.iter().all(|o| kampf.tag(o).stand == Stand::Forest),
        "a small Scots pine of the Kampfzone is not a forest model"
    );
}

#[test]
fn without_a_1f_model_the_belt_keeps_the_small_pines() {
    let mut v = belt_with(project());
    v.tags.retain(|_, t| {
        !(t.species == "pinussylvestris"
            && t.size == 1
            && t.stand == naves_core::vegetation::tags::Stand::Forest)
    });
    let objects = corner(&v);
    let belt: Vec<&GeneratedObject> = small_pines(&v, &objects)
        .into_iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine"))
        .collect();
    assert!(belt.len() > 50, "{} belt pines", belt.len());
    assert!(
        belt.iter()
            .all(|o| v.tag(o).stand == naves_core::vegetation::tags::Stand::Solitary)
    );
}

#[test]
fn without_scots_pines_the_belt_takes_bushes_in_their_place() {
    let mut v = belt_with(project());
    let with = corner(&v);
    let before = of(&with, "dwarf_pine").len();
    v.tags.retain(|_, t| t.species != "pinussylvestris");
    let without = corner(&v);
    let belt = of(&without, "dwarf_pine");
    assert!(before > 100, "{before} plants in the belt");
    assert_eq!(belt.len(), before, "every plant keeps its place");
    let bushes = belt
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Bush)
        .count();
    // (the few others are the single trees of the Kampfzone)
    assert!(
        bushes * 10 > belt.len() * 9,
        "{bushes} bushes of {}",
        belt.len()
    );
}

#[test]
fn belt_pines_stand_at_scale_one() {
    let v = belt_with(project());
    let objects = corner(&v);
    let belt: Vec<f64> = small_pines(&v, &objects)
        .iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine"))
        .map(|o| o.scale)
        .collect();
    assert!(belt.len() > 50);
    assert!(belt.iter().all(|s| (s - 1.0).abs() < 1e-9), "{belt:?}");
}

#[test]
fn the_belt_pine_scale_moves_no_other_plant() {
    // the belt's other plants and the plants of the forest below keep their places and scales
    let key = |o: &GeneratedObject| format!("{:?} {:.6} {:.6} {:.6}", o.id, o.x, o.y, o.scale);
    let picked = corner(&belt_with(project()));
    let mut p = project();
    p.vegetation.belt_pine_scale = (0.9, 0.9);
    let other = corner(&belt_with(p));
    let ids = |o: &[GeneratedObject]| o.iter().map(|o| format!("{:?}", o.id)).collect::<Vec<_>>();
    assert_eq!(ids(&picked), ids(&other));
    let v = belt_with(project());
    for (a, b) in picked.iter().zip(&other) {
        if !small_pines(&v, std::slice::from_ref(a)).is_empty() {
            continue;
        }
        assert_eq!(key(a), key(b));
    }
}

// --- forests and tree groups grow in stands, spaced by their crowns (design 9.9) ---------------------------------------

/// A project whose `forest` and `tree_group` presets are the default ones, with the density variation of `variation`.
fn stand_project(variation: f64) -> Project {
    let mut p = project();
    p.vegetation.density_variation = variation;
    p
}

/// A forest of the whole 100 to 900 m square, named by one OpenStreetMap area with the tags `extra`.
fn tagged_forest(p: Project, extra: &[(&str, &str)]) -> Veg {
    let mut osm = Osm::new(&p);
    let mut pairs = vec![("landuse", "forest")];
    pairs.extend_from_slice(extra);
    osm.rect(1, &pairs, 100.0, 100.0, 900.0, 900.0);
    Veg::new(
        p,
        Some(&forest_cover),
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    )
}

/// The trees of the `forest` fill that stand in the square from `lo` to `hi`.
fn forest_trees(objects: &[GeneratedObject], lo: f64, hi: f64) -> Vec<&GeneratedObject> {
    of(objects, "forest")
        .into_iter()
        .filter(|o| within_box(o, lo, lo, hi, hi))
        .collect()
}

fn species_share(v: &Veg, trees: &[&GeneratedObject], prefix: &str) -> f64 {
    trees
        .iter()
        .filter(|o| v.tag(o).species.starts_with(prefix))
        .count() as f64
        / trees.len() as f64
}

#[test]
fn oaks_stand_further_apart_than_spruces() {
    let count = |species: &str| {
        let v = tagged_forest(stand_project(0.0), &[("species", species)]);
        let objects = v.run(300.0, 300.0, 500.0, 500.0);
        forest_trees(&objects, 300.0, 500.0).len()
    };
    let (oaks, spruces) = (count("Quercus robur"), count("Picea abies"));
    assert!(spruces > 100, "{spruces} spruces in 4 ha");
    assert!(oaks > 10, "{oaks} oaks in 4 ha");
    assert!(
        oaks * 3 < spruces,
        "{} oaks and {} spruces per ha",
        oaks as f64 / 4.0,
        spruces as f64 / 4.0
    );
}

#[test]
fn a_monoculture_is_at_least_90_percent_one_species() {
    let v = plain(stand_project(0.5), Some(&forest_cover));
    let objects = v.run(100.0, 100.0, 900.0, 900.0);
    let seed = v.p.vegetation.seed;
    let mut stands: BTreeMap<u64, (bool, Vec<&GeneratedObject>)> = BTreeMap::new();
    for o in of(&objects, "forest") {
        let at = (o.x, o.y);
        let s = stand_at(seed, &v.p.scale, v.forest.wood(at), at);
        stands.entry(s.key).or_default().1.push(o);
        stands.entry(s.key).or_default().0 = s.monoculture;
    }
    let mut checked = 0;
    for (monoculture, trees) in stands.values() {
        if !*monoculture || trees.len() < 30 {
            continue;
        }
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for o in trees {
            *by.entry(v.tag(o).species.as_str()).or_default() += 1;
        }
        let main = *by.values().max().unwrap() as f64 / trees.len() as f64;
        assert!(main >= 0.9, "{main} of {} trees: {by:?}", trees.len());
        checked += 1;
    }
    assert!(checked >= 5, "{checked} monocultures of 30 trees or more");
}

#[test]
fn half_the_ground_is_under_crowns() {
    for variation in [0.5, 1.0] {
        let v = plain(stand_project(variation), Some(&forest_cover));
        let objects = v.run(300.0, 300.0, 556.0, 556.0);
        // away from the edge: the 256 m square of the middle
        let trees = forest_trees(&objects, 300.0, 556.0);
        let share = covered_ground(&v, &trees, 300.0, 256.0);
        assert!(share >= 0.5, "density_variation {variation}: {share}");
    }
}

/// A forest of 100 to 900 m of one pine band under `climate`, every model with a crown of 4 m, so that the climates
/// differ in nothing but their climate.
fn climate_forest(climate: Climate, mut p: Project) -> Veg {
    p.climate = climate;
    one_band(&mut p, 1200.0, 0.0, &[("pinus", 100.0)]);
    let mut v = plain(p, Some(&forest_cover));
    v.crowns.values_mut().for_each(|r| *r = 4.0);
    v
}

/// The number of forest trees and the covered share of the ground in the middle of [`climate_forest`].
fn climate_count(climate: Climate, p: Project) -> (usize, f64) {
    let v = climate_forest(climate, p);
    let objects = v.run(256.0, 256.0, 767.0, 767.0);
    let trees = forest_trees(&objects, 256.0, 768.0);
    (trees.len(), covered_ground(&v, &trees, 256.0, 512.0))
}

#[test]
fn cold_and_dry_forests_are_thinner() {
    // design 9.9: the climate thins the crown spaced forest like `density` 0.8 (cold) and 0.48 (dry)
    let (temperate, temperate_cover) = climate_count(Climate::Temperate, stand_project(0.5));
    let (cold, cold_cover) = climate_count(Climate::Cold, stand_project(0.5));
    let (dry, dry_cover) = climate_count(Climate::Dry, stand_project(0.5));
    let ratio = |n: usize| n as f64 / temperate as f64;
    // measured: 4193, 3400 and 2133 trees (ratios 0.81 and 0.51); cover 0.73, 0.63 and 0.40
    assert!(temperate > 1000, "{temperate} trees");
    assert!((0.77..0.86).contains(&ratio(cold)), "cold {}", ratio(cold));
    assert!((0.46..0.56).contains(&ratio(dry)), "dry {}", ratio(dry));
    assert!((0.69..0.78).contains(&temperate_cover), "{temperate_cover}");
    assert!((0.58..0.68).contains(&cold_cover), "{cold_cover}");
    // below the 50 % that hold in a temperate climate
    assert!((0.35..0.45).contains(&dry_cover), "{dry_cover}");
}

#[test]
fn the_climate_leaves_a_fill_of_the_project_alone() {
    let count = |climate| {
        let mut p = stand_project(0.5);
        p.fills.push(override_fill("forest", 4.5, 250.0));
        climate_count(climate, p).0
    };
    let temperate = count(Climate::Temperate);
    assert!(temperate > 1000, "{temperate} trees");
    assert_eq!(count(Climate::Cold), temperate);
    assert_eq!(count(Climate::Dry), temperate);
}

#[test]
fn a_dry_or_cold_tree_group_keeps_its_wider_crowns_apart() {
    for (climate, factor) in [(Climate::Cold, 0.8_f64), (Climate::Dry, 0.48)] {
        let mut p = stand_project(0.0);
        p.climate = climate;
        let v = plain(p, Some(&group_cover));
        let objects = corner(&v);
        let trees = of(&objects, "tree_group");
        assert!(
            trees.len() > v.forest.groups().len(),
            "{} trees",
            trees.len()
        );
        for (i, a) in trees.iter().enumerate() {
            for b in trees.iter().skip(i + 1) {
                let apart = (a.x - b.x).hypot(a.y - b.y);
                let k = 0.65 / factor.sqrt();
                let wanted = 3.0_f64.max(k * (crown_of(&v, a) + crown_of(&v, b)));
                assert!(
                    apart >= wanted - 1.0e-6,
                    "{climate:?}: {apart} m, wanted {wanted}"
                );
            }
        }
    }
}

#[test]
fn a_dense_stand_keeps_the_closest_k_in_every_climate() {
    for climate in [Climate::Temperate, Climate::Cold, Climate::Dry] {
        let mut p = stand_project(0.0);
        p.climate = climate;
        p.vegetation.tree_line_profile = Some(TreeLineProfile::Alpine);
        one_band(&mut p, 2000.0, 0.0, &[("pinus", 100.0)]);
        let mut v = Veg::new(
            p,
            Some(&forest_cover),
            OsmData::default(),
            Surroundings::default(),
            northward(1500.0, 0.6),
        );
        v.crowns.values_mut().for_each(|r| *r = 4.0);
        let objects = v.run(256.0, 512.0, 767.0, 767.0);
        let stand: Vec<_> = of(&objects, "forest")
            .into_iter()
            .filter(|o| {
                (1850.0..1950.0).contains(&eff(&v, (o.x, o.y)))
                    && in_stand_zone(&v, 2000.0, (o.x, o.y)).1
            })
            .collect();
        let mut nearest = f64::INFINITY;
        for (i, a) in stand.iter().enumerate() {
            for b in stand.iter().skip(i + 1) {
                let d = (a.x - b.x).hypot(a.y - b.y);
                nearest = nearest.min(d / (crown_of(&v, a) + crown_of(&v, b)));
            }
        }
        assert!(stand.len() > 50, "{climate:?}: {} trees", stand.len());
        assert!(
            (0.65 - 1.0e-9..0.65 * 1.1).contains(&nearest),
            "{climate:?}: the nearest pair of a stand keeps {nearest} of its crowns"
        );
    }
}

#[test]
fn an_osm_species_makes_the_wood() {
    let main = |extra: &[(&str, &str)], prefix: &str| {
        let v = tagged_forest(stand_project(0.5), extra);
        let objects = v.run(256.0, 256.0, 767.0, 767.0);
        let trees = forest_trees(&objects, 256.0, 768.0);
        assert!(trees.len() > 1000, "{} trees", trees.len());
        species_share(&v, &trees, prefix)
    };
    let beech = main(&[("species", "Fagus sylvatica")], "fagus");
    assert!(beech >= 0.9, "beech {beech}");
    // a genus names every species of it
    let spruce = main(&[("genus", "Picea")], "picea");
    assert!(spruce >= 0.9, "spruce {spruce}");
    // two names share the main part equally
    let v = tagged_forest(
        stand_project(0.5),
        &[("species", "Quercus robur; Fagus sylvatica")],
    );
    let objects = v.run(256.0, 256.0, 767.0, 767.0);
    let trees = forest_trees(&objects, 256.0, 768.0);
    let (oak, beech) = (
        species_share(&v, &trees, "quercus"),
        species_share(&v, &trees, "fagus"),
    );
    assert!(oak + beech >= 0.9, "oak {oak}, beech {beech}");
    assert!(oak > 0.3 && beech > 0.3, "oak {oak}, beech {beech}");
}

#[test]
fn an_unknown_osm_species_counts_as_untagged() {
    let run = |extra: &[(&str, &str)]| -> Vec<_> {
        let v = tagged_forest(stand_project(0.5), extra);
        let objects = v.run(256.0, 256.0, 767.0, 511.0);
        forest_trees(&objects, 0.0, 1000.0)
            .iter()
            .map(|o| key_of(o))
            .collect()
    };
    let untagged = run(&[]);
    assert!(untagged.len() > 1000, "{} trees", untagged.len());
    assert_eq!(untagged, run(&[("species", "Abies alba")]));
    // one name the game has and one it has not: the stands are those of the name it has
    assert_eq!(
        run(&[("species", "Fagus sylvatica")]),
        run(&[("species", "Abies alba; Fagus sylvatica")])
    );
}

#[test]
fn a_leaf_type_limits_the_main_species() {
    for (leaf, wanted) in [
        ("needleleaved", Leaf::Needleleaved),
        ("broadleaved", Leaf::Broadleaved),
    ] {
        for extra in [
            vec![("leaf_type", leaf)],
            // a species of the other leaf type: no model of the right one, so the area counts as untagged
            vec![
                ("leaf_type", leaf),
                (
                    "species",
                    if leaf == "needleleaved" {
                        "Fagus sylvatica"
                    } else {
                        "Picea abies"
                    },
                ),
            ],
        ] {
            let v = tagged_forest(stand_project(0.5), &extra);
            let objects = v.run(256.0, 256.0, 767.0, 511.0);
            let trees = forest_trees(&objects, 0.0, 1000.0);
            assert!(trees.len() > 500, "{} trees", trees.len());
            let wrong = trees.iter().filter(|o| v.tag(o).leaf != wanted).count();
            assert_eq!(wrong, 0, "{extra:?}: {wrong} of {} trees", trees.len());
        }
    }
}

fn override_fill(id: &str, spacing_m: f64, density_per_ha: f64) -> FillSetting {
    FillSetting {
        id: id.into(),
        form: FillForm::Tree,
        spacing_m,
        density_per_ha,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: BTreeMap::new(),
    }
}

#[test]
fn a_fill_of_the_project_keeps_its_spacing() {
    let mut p = stand_project(0.0);
    p.fills.push(override_fill("forest", 4.5, 250.0));
    p.fills.push(override_fill("tree_group", 4.5, 250.0));
    let presets = project_presets(&p);
    assert!(!presets["forest"].crowns && !presets["tree_group"].crowns);
    let v = plain(p, Some(&forest_cover));
    let objects = v.run(300.0, 300.0, 500.0, 500.0);
    let trees = forest_trees(&objects, 300.0, 500.0);
    let per_ha = trees.len() as f64 / 4.0;
    assert!((225.0..=275.0).contains(&per_ha), "{per_ha} trees per ha");
    let share = |size: u8| {
        trees.iter().filter(|o| v.tag(o).size == size).count() as f64 / trees.len() as f64
    };
    assert!((0.4..=0.6).contains(&share(3)), "size 3: {}", share(3));
    assert!((0.27..=0.43).contains(&share(2)), "size 2: {}", share(2));
    assert!((0.08..=0.22).contains(&share(1)), "size 1: {}", share(1));
    let mut nearest = f64::INFINITY;
    for (i, a) in trees.iter().enumerate() {
        for b in trees.iter().skip(i + 1) {
            nearest = nearest.min((a.x - b.x).hypot(a.y - b.y));
        }
    }
    assert!(nearest >= 4.5 - 1.0e-9, "two trees {nearest} m apart");
    // the density noise of design 9.8 still applies to the fill of the project
    let loose = plain(
        {
            let mut p = stand_project(0.5);
            p.fills.push(override_fill("forest", 4.5, 250.0));
            p
        },
        Some(&forest_cover),
    );
    let thinned = forest_trees(&loose.run(300.0, 300.0, 500.0, 500.0), 300.0, 500.0).len();
    assert!(thinned < trees.len(), "{thinned} against {}", trees.len());
}

#[test]
fn a_forest_tile_is_the_same_alone() {
    let v = plain(stand_project(0.5), Some(&forest_cover));
    let input = v.input();
    let fills = vegetation_fills(&input);
    let key = |o: &GeneratedObject| {
        (
            format!("{:?}", o.id),
            o.model.clone(),
            o.x.to_bits(),
            o.y.to_bits(),
        )
    };
    let all = place_fills(
        &input,
        &fills,
        Some(&[(1, 1), (2, 1), (1, 2), (2, 2), (0, 0), (3, 3)]),
    );
    for tile in [(2, 2), (1, 1)] {
        let alone = place_fills(&input, &fills, Some(&[tile]));
        let on_tile = |o: &&GeneratedObject| {
            (o.x / 256.0).floor() as i32 == tile.0 && (o.y / 256.0).floor() as i32 == tile.1
        };
        let want: Vec<_> = all.iter().filter(on_tile).map(key).collect();
        let got: Vec<_> = alone.iter().filter(on_tile).map(key).collect();
        assert!(got.len() > 100, "{} trees in tile {tile:?}", got.len());
        assert_eq!(want, got, "tile {tile:?}");
    }
}

#[test]
fn a_tree_group_keeps_its_crowns_apart() {
    let v = plain(stand_project(0.5), Some(&group_cover));
    let groups = v.forest.groups().to_vec();
    let objects = corner(&v);
    let trees = of(&objects, "tree_group");
    assert!(trees.len() > groups.len(), "{} trees", trees.len());
    for (i, a) in trees.iter().enumerate() {
        for b in trees.iter().skip(i + 1) {
            let apart = (a.x - b.x).hypot(a.y - b.y);
            // the closest stands keep 0.65 of the crowns
            let wanted = 3.0_f64.max(0.65 * (crown_of(&v, a) + crown_of(&v, b)));
            assert!(
                apart >= wanted - 1.0e-6,
                "{} and {}: {apart} m, wanted {wanted}",
                a.model,
                b.model
            );
        }
    }
}

#[test]
fn density_scales_the_forest() {
    let count = |density: f64| {
        let mut p = stand_project(0.5);
        p.vegetation.density = density;
        let v = plain(p, Some(&forest_cover));
        forest_trees(&v.run(300.0, 300.0, 500.0, 500.0), 300.0, 500.0).len()
    };
    let (none, half, one, two) = (count(0.0), count(0.5), count(1.0), count(2.0));
    assert_eq!(none, 0);
    assert!(0 < half && half < one && one < two, "{half} {one} {two}");
}

#[test]
fn a_tree_groups_disc_has_a_hole_only_with_a_fill_of_the_project() {
    let discs = |p: Project| {
        let v = plain(p, Some(&group_cover));
        let fills = vegetation_fills(&v.input());
        let groups: Vec<_> = fills
            .areas
            .iter()
            .filter(|a| a.preset == "tree_group")
            .map(|a| (a.rings.len(), a.density_factor))
            .collect();
        let centres = fills
            .points
            .iter()
            .filter(|p| p.preset == "tree_group")
            .count();
        (groups, centres)
    };
    // the crowns keep the centre tree's own crown free: no hole, factor 1
    let (default, centres) = discs(stand_project(0.0));
    assert!(
        !default.is_empty() && centres >= default.len(),
        "{default:?} {centres}"
    );
    assert!(default.iter().all(|d| *d == (1, 1.0)), "{default:?}");
    // a `[[fill]]` keeps the hole around the centre tree and a factor above 1
    let mut p = stand_project(0.0);
    p.fills.push(override_fill("tree_group", 4.5, 250.0));
    let (own, own_centres) = discs(p);
    assert_eq!(own.len(), default.len());
    assert_eq!(own_centres, centres);
    assert!(own.iter().all(|d| *d == (2, 2.0)), "{own:?}");
}

// --- the soft forest edge (design 9.9) ------------------------------------------------------------------------------

/// The distance of an object from the outline of the forest in real metres, positive inside, without the noise that
/// shifts the outline.
fn plain_real_m(v: &Veg, o: &GeneratedObject) -> f64 {
    v.forest.signed_edge_m((o.x, o.y)) / v.p.scale.horizontal
}

/// The forest of 100 to 900 m (`forest_cover`) with the OpenStreetMap areas `osm` laid out by `lay`.
fn edge_veg(p: Project, hm: Heightmap, lay: impl FnOnce(&mut Osm)) -> Veg {
    let mut osm = Osm::new(&p);
    lay(&mut osm);
    Veg::new(
        p,
        Some(&forest_cover),
        osm.data,
        Surroundings::default(),
        hm,
    )
}

fn plain_edge() -> Veg {
    edge_veg(project(), flat_sized(1000.0), |_| {})
}

/// The edge objects beside the western outline, in the two tiles from y = 0 to 512.
fn west_edge(v: &Veg) -> Vec<GeneratedObject> {
    v.run(40.0, 100.0, 255.0, 511.0)
}

#[test]
fn the_edge_wanders() {
    // the outline of the forest is the straight line x = 100; the innermost forest tree of every 10 m of it lies at a
    // distance that varies by more than 4 m real over 400 m
    let v = plain_edge();
    let objects = v.run(100.0, 100.0, 255.0, 899.0);
    let mut innermost: BTreeMap<i64, f64> = BTreeMap::new();
    for o in of(&objects, "forest")
        .into_iter()
        .filter(|o| within_box(o, 0.0, 100.0, 400.0, 900.0))
    {
        let strip = ((o.y - 100.0) / 10.0).floor() as i64;
        let d = plain_real_m(&v, o);
        let e = innermost.entry(strip).or_insert(d);
        *e = e.min(d);
    }
    let middle: Vec<f64> = (20..60)
        .filter_map(|s| innermost.get(&s).copied())
        .collect();
    assert!(middle.len() >= 38, "{} strips with trees", middle.len());
    let lo = middle.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = middle.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(
        hi - lo > 4.0,
        "the innermost trees lie {lo} to {hi} m real inside"
    );
    // the forest begins 10 m real from the outline shifted by up to 6 m: where the noise pulls the outline in, trees
    // stand closer than 10 m to the plain outline (the plain outline allows none)
    let nearest = innermost.values().copied().fold(f64::INFINITY, f64::min);
    assert!(
        nearest < 8.0,
        "the innermost tree of all stands {nearest} m real inside"
    );
}

#[test]
fn the_edge_goes_from_bushes_to_small_trees_to_forest() {
    let v = plain_edge();
    // (all the height of the western outline: the shares of bushes need it)
    let objects = v.run(40.0, 100.0, 255.0, 899.0);
    let edge = of(&objects, "forest_edge");
    let bush_share = |from: f64, to: f64| {
        let in_range: Vec<_> = edge
            .iter()
            .filter(|o| (from..to).contains(&plain_real_m(&v, o)))
            .collect();
        assert!(
            in_range.len() > 30,
            "{} edge plants at {from} to {to}",
            in_range.len()
        );
        in_range
            .iter()
            .filter(|o| v.tag(o).kind == ModelKind::Bush)
            .count() as f64
            / in_range.len() as f64
    };
    let (at_outline, middle, inside) = (
        bush_share(0.0, 4.0),
        bush_share(6.0, 10.0),
        bush_share(14.0, 24.0),
    );
    assert!(at_outline > 0.75, "bushes at the outline: {at_outline}");
    assert!(
        at_outline > middle + 0.1 && middle > inside + 0.1,
        "{at_outline} {middle} {inside}"
    );
    assert!(inside < 0.55, "bushes deep in the edge: {inside}");
    // outside the outline (and the noise) only bushes
    assert!(
        edge.iter()
            .filter(|o| plain_real_m(&v, o) < -6.0)
            .all(|o| v.tag(o).kind == ModelKind::Bush)
    );
    // no tree of size 3 within 4 m real inside the unshifted outline (the forest starts 10 m shifted by up to 6)
    let trees: Vec<_> = objects
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && (0.0..4.0).contains(&plain_real_m(&v, o)))
        .collect();
    assert!(trees.len() > 5, "{} trees in the first 4 m", trees.len());
    assert!(trees.iter().all(|o| v.tag(o).size <= 2 || is_fruit(&v, o)));
    // and the forest proper is there further in, with size 3 trees
    assert!(
        of(&objects, "forest")
            .iter()
            .any(|o| v.tag(o).size == 3 && plain_real_m(&v, o) > 18.0)
    );
}

/// A square of ground of the class `tags` at the given corners, laid beside the forest of 100 to 900 m.
fn ground_rect(osm: &mut Osm, id: i64, tags: &[(&str, &str)], x0: f64, y0: f64, x1: f64, y1: f64) {
    osm.rect(id, tags, x0, y0, x1, y1);
}

#[test]
fn bushes_reach_into_a_meadow_but_not_onto_a_field() {
    // a meadow to the west, farmland to the east, a settlement to the north and an orchard to the south
    let v = edge_veg(project(), flat_sized(1000.0), |osm| {
        ground_rect(osm, 1, &[("landuse", "meadow")], 0.0, 100.0, 100.0, 900.0);
        ground_rect(
            osm,
            2,
            &[("landuse", "farmland")],
            900.0,
            100.0,
            1000.0,
            900.0,
        );
        ground_rect(
            osm,
            3,
            &[("landuse", "residential")],
            100.0,
            900.0,
            900.0,
            1000.0,
        );
        ground_rect(osm, 4, &[("landuse", "orchard")], 100.0, 0.0, 900.0, 100.0);
    });
    let input = v.input();
    let class_at = |x: f64, y: f64| v.surfaces.at(x, y);
    assert_eq!(class_at(60.0, 500.0), SurfaceClass::Meadow);
    assert_eq!(class_at(950.0, 500.0), SurfaceClass::Farmland);
    assert_eq!(class_at(500.0, 950.0), SurfaceClass::Settlement);
    assert_eq!(class_at(500.0, 50.0), SurfaceClass::Orchard);
    let objects = v.run(0.0, 0.0, 1000.0, 1000.0);
    let outside: Vec<&GeneratedObject> = objects
        .iter()
        .filter(|o| {
            let n = o.id.feature.split([':', '/']).next().unwrap_or_default();
            matches!(n, "forest" | "forest_edge" | "undergrowth")
                && v.forest.signed_edge_m((o.x, o.y)) < 0.0
        })
        .collect();
    // on the meadow: some, and none beyond 16 m real (8 m on the map), bushes only
    let on_meadow = |o: &GeneratedObject| o.x < 100.0 && o.y > 100.0 && o.y < 900.0;
    let west: Vec<_> = outside.iter().filter(|o| on_meadow(o)).collect();
    assert!(west.len() > 20, "{} plants on the meadow", west.len());
    assert!(
        west.iter().all(|o| o.x > 99.6 - 8.0 - 0.1),
        "a plant beyond 16 m real"
    );
    // (only bushes outside the shifted outline; a tree stands where the noise has moved the outline outwards)
    assert!(
        west.iter()
            .filter(|o| edge_real_m(&input, (o.x, o.y)) < 0.0)
            .all(|o| v.tag(o).kind == ModelKind::Bush)
    );
    // outside the forest cells on grass and meadow only: nothing on the field, the settlement, the orchard, scrub
    // (the cells at the corners of the areas are grass)
    let bad: Vec<_> = outside
        .iter()
        .filter(|o| {
            !matches!(
                v.surfaces.at(o.x, o.y),
                SurfaceClass::Grass | SurfaceClass::Meadow
            )
        })
        .map(|o| (o.x, o.y, v.surfaces.at(o.x, o.y)))
        .collect();
    assert!(bad.is_empty(), "{:?}", bad.first());
}

#[test]
fn the_hedge_outside_grows_in_clumps() {
    let v = plain_edge();
    let input = v.input();
    let (seed, scale) = (v.p.vegetation.seed, v.p.scale.clone());
    let objects = west_edge(&v);
    // every plant of the edge that stands outside the shifted outline stands in a clump
    let outside: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| edge_real_m(&input, (o.x, o.y)) < 0.0)
        .collect();
    assert!(
        outside.len() > 20,
        "{} plants outside the outline",
        outside.len()
    );
    assert!(
        outside
            .iter()
            .all(|o| in_edge_clump(seed, &scale, (o.x, o.y)))
    );
    // the clumps leave the lower 40 % of the noise bare
    let mut clumps = 0_i32;
    let mut total = 0_i32;
    for i in 0..400 {
        for j in 0..400 {
            let at = (2.0 * f64::from(i), 2.0 * f64::from(j));
            clumps += i32::from(in_edge_clump(seed, &scale, at));
            total += 1;
        }
    }
    let share = f64::from(clumps) / f64::from(total);
    assert!(
        (0.5..=0.7).contains(&share),
        "{share} of the ground in clumps"
    );
}

#[test]
fn nothing_of_the_edge_stands_on_a_road() {
    let v = Veg::new(
        project(),
        Some(&forest_cover),
        OsmData::default(),
        road_strip(500.0, 3.0),
        flat_sized(1000.0),
    );
    let objects = v.run(40.0, 400.0, 255.0, 600.0);
    let edge = of(&objects, "forest_edge");
    assert!(
        edge.iter().filter(|o| (o.y - 500.0).abs() < 40.0).count() > 20,
        "edge plants beside the road"
    );
    for o in objects.iter().filter(|o| o.x < 256.0) {
        let keep = if v.tag(o).kind == ModelKind::Tree {
            6.0
        } else {
            4.0
        };
        let d = (o.y - 500.0).abs();
        assert!(
            d >= keep - 1.0e-6,
            "{} of {} at {d} m from the road",
            o.model,
            o.id.feature
        );
    }
}

#[test]
fn edge_trees_are_small() {
    let v = plain_edge();
    let objects = west_edge(&v);
    let trees: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .collect();
    assert!(trees.len() > 100, "{} edge trees", trees.len());
    assert!(
        trees.iter().all(|o| v.crowns[&o.model] <= 5.0),
        "{:?}",
        trees
            .iter()
            .find(|o| v.crowns[&o.model] > 5.0)
            .map(|o| (&o.model, v.crowns[&o.model]))
    );
    // (a wild fruit tree has no size limit, only the crown's)
    assert!(trees.iter().all(|o| v.tag(o).size <= 2 || is_fruit(&v, o)));
}

#[test]
fn a_band_whose_trees_are_all_large_gets_its_smallest_crown() {
    // every model has a crown of more than 5 m, one model of the band's spruce has the least: the edge takes it
    let mut v = plain_edge();
    let small = v
        .tags
        .iter()
        .find(|(_, t)| {
            t.species.starts_with("picea")
                && t.kind == ModelKind::Tree
                && t.size == 1
                && t.variant.is_none()
                && t.climate.contains(&Climate::Temperate)
        })
        .map(|(m, _)| m.clone())
        .unwrap();
    for (m, r) in &mut v.crowns {
        *r = if *m == small { 6.0 } else { 9.0 };
    }
    let objects = west_edge(&v);
    let trees: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .collect();
    assert!(trees.len() > 50, "{} edge trees", trees.len());
    assert!(
        trees.iter().all(|o| o.model == small),
        "{:?}",
        trees.iter().find(|o| o.model != small).map(|o| &o.model)
    );
}

fn is_fruit(v: &Veg, o: &GeneratedObject) -> bool {
    let t = v.tag(o);
    t.kind == ModelKind::Tree
        && t.fruit
        && ["malus", "pyrus", "prunus"]
            .iter()
            .any(|p| t.species.starts_with(p))
}

/// The share of fruit trees among the edge trees of `objects` that satisfy `keep`, and how many trees that is.
fn fruit_share(
    v: &Veg,
    objects: &[GeneratedObject],
    keep: impl Fn(&GeneratedObject) -> bool,
) -> (f64, usize) {
    let trees: Vec<_> = of(objects, "forest_edge")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && keep(o))
        .collect();
    let fruit = trees.iter().filter(|o| is_fruit(v, o)).count();
    (fruit as f64 / trees.len().max(1) as f64, trees.len())
}

#[test]
fn fruit_trees_stand_at_lowland_edges() {
    // settlement ground to the west and the north (within 300 m real = 150 m of the outline), none near the others
    let v = edge_veg(project(), flat_sized(1000.0), |osm| {
        ground_rect(
            osm,
            1,
            &[("landuse", "residential")],
            0.0,
            100.0,
            90.0,
            900.0,
        );
        ground_rect(
            osm,
            2,
            &[("landuse", "residential")],
            100.0,
            910.0,
            900.0,
            1000.0,
        );
    });
    let objects = v.run(0.0, 0.0, 1000.0, 1000.0);
    // the western and the northern edge lie within 150 m of it, the southern and the eastern one do not
    let (near, near_n) = fruit_share(&v, &objects, |o| {
        (o.x < 200.0 && o.y > 110.0) || o.y > 800.0
    });
    let (far, far_n) = fruit_share(&v, &objects, |o| o.x > 300.0 && o.y < 750.0);
    assert!(
        near_n > 100 && far_n > 100,
        "{near_n} and {far_n} edge trees"
    );
    assert!(
        (0.13..=0.27).contains(&near),
        "near a village: {near} of {near_n}"
    );
    assert!(
        (0.03..=0.10).contains(&far),
        "far from villages: {far} of {far_n}"
    );
    // wild apple, pear and plum only, none with a variant, none with a crown above 5 m
    assert!(
        of(&objects, "forest_edge")
            .iter()
            .filter(|o| is_fruit(&v, o))
            .all(|o| v.tag(o).variant.is_none() && v.crowns[&o.model] <= 5.0)
    );
    // none above the lowest band (800 m), and none on a cold or a dry map
    let high = edge_veg(project(), flat_sized_at(1000.0, 1100.0), |_| {});
    let objects = high.run(40.0, 100.0, 255.0, 511.0);
    let (fruit, n) = fruit_share(&high, &objects, |_| true);
    assert!(n > 50, "{n} edge trees at 1100 m");
    assert!(fruit.abs() < f64::EPSILON, "{fruit} fruit trees at 1100 m");
    for climate in [Climate::Cold, Climate::Dry] {
        let mut p = project();
        p.climate = climate;
        let v = edge_veg(p, flat_sized(1000.0), |_| {});
        let objects = v.run(40.0, 100.0, 255.0, 511.0);
        let (fruit, n) = fruit_share(&v, &objects, |_| true);
        assert!(n > 50, "{n} edge trees under {climate:?}");
        assert!(
            fruit.abs() < f64::EPSILON,
            "{fruit} fruit trees under {climate:?}"
        );
    }
}

fn flat_sized_at(size_m: f64, height: f32) -> Heightmap {
    Heightmap {
        size: 256,
        cell_m: (size_m / 256.0) as f32,
        h: vec![height; 256 * 256],
    }
}

#[test]
fn an_all_forest_map_has_no_edge_plants() {
    let p = project();
    let v = Veg::new(
        p,
        Some(&|_, _| 10),
        OsmData::default(),
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let objects = v.run(0.0, 0.0, 1000.0, 1000.0);
    assert_eq!(of(&objects, "forest_edge").len(), 0);
    assert!(of(&objects, "forest").len() > 1000);
    assert!(of(&objects, "undergrowth").len() > 100);
}

#[test]
fn a_tiny_wood_still_has_plants() {
    // 0.12 and 0.15 ha real are 300 and 375 m2 on the map at half scale; the noise differs from place to place
    for ha in [0.12_f64, 0.15] {
        let side = (ha * 10_000.0 * 0.25).sqrt();
        for (x0, y0) in [
            (110.0, 130.0),
            (180.0, 60.0),
            (830.0, 120.0),
            (90.0, 850.0),
            (880.0, 900.0),
        ] {
            let v = Veg::new(
                project(),
                Some(&move |x, y| {
                    if inside(x, y, x0, x0 + side, y0, y0 + side) {
                        10
                    } else {
                        30
                    }
                }),
                OsmData::default(),
                Surroundings::default(),
                flat_sized(1000.0),
            );
            assert!(
                v.forest.is_forest((x0 + side / 2.0, y0 + side / 2.0)),
                "the wood of {ha} ha is no tree group"
            );
            let objects = v.run(x0 - 50.0, y0 - 50.0, x0 + 50.0, y0 + 50.0);
            let plants: Vec<_> = objects
                .iter()
                .filter(|o| within_box(o, x0 - 20.0, y0 - 20.0, x0 + side + 20.0, y0 + side + 20.0))
                .filter(|o| {
                    let n = o.id.feature.split([':', '/']).next().unwrap_or_default();
                    matches!(n, "forest" | "forest_edge" | "undergrowth")
                })
                .collect();
            let trees = plants
                .iter()
                .filter(|o| v.tag(o).kind == ModelKind::Tree)
                .count();
            assert!(
                plants.len() >= 10,
                "{} plants of a {ha} ha wood at {x0} {y0}",
                plants.len()
            );
            assert!(
                trees >= TREES_OF_A_TINY_WOOD,
                "{trees} trees of a {ha} ha wood at {x0} {y0}"
            );
        }
    }
}

/// The least number of trees (of the forest and its edge) that a wood of 0.12 ha real has.
const TREES_OF_A_TINY_WOOD: usize = 1;

#[test]
fn the_soft_edge_is_tile_local() {
    let make = |hm: Heightmap| forest_on(hm);
    assert_tile_local(
        &make,
        &flat_sized(1000.0),
        60.0,
        &["forest_edge", "undergrowth", "forest"],
        200,
    );
    // and the fruit trees of a village's edge too
    let village = |hm: Heightmap| {
        edge_veg(project(), hm, |osm| {
            ground_rect(osm, 1, &[("landuse", "residential")], 0.0, 0.0, 90.0, 300.0);
        })
    };
    assert_tile_local(&village, &flat_sized(1000.0), 60.0, &["forest_edge"], 100);
}

#[test]
fn half_scale_halves_the_edge() {
    // the same forest at the scales 0.5 and 0.25: the plants of the edge reach as far in real metres, so half as far
    // on the map at the smaller scale
    let reach = |scale: f64| {
        let mut p = project();
        p.scale.horizontal = scale;
        let lo = 200.0 * scale;
        let hi = 1800.0 * scale;
        let v = Veg::new(
            p,
            Some(&move |x, y| if inside(x, y, lo, hi, lo, hi) { 10 } else { 30 }),
            OsmData::default(),
            Surroundings::default(),
            flat_sized(2000.0 * scale),
        );
        let objects = v.run(0.0, 0.0, 2000.0 * scale, 2000.0 * scale);
        let edge = of(&objects, "forest_edge");
        let signed: Vec<f64> = edge
            .iter()
            .map(|o| v.forest.signed_edge_m((o.x, o.y)))
            .collect();
        assert!(
            signed.len() > 200,
            "{} edge plants at {scale}",
            signed.len()
        );
        (
            signed.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            -signed.iter().copied().fold(f64::INFINITY, f64::min),
        )
    };
    let (in_half, out_half) = reach(0.5);
    let (in_quarter, out_quarter) = reach(0.25);
    for (half, quarter, what) in [
        (in_half, in_quarter, "inside"),
        (out_half, out_quarter, "outside"),
    ] {
        let ratio = quarter / half;
        assert!(
            (0.42..=0.58).contains(&ratio),
            "{what}: {quarter} m against {half} m"
        );
    }
    // in real metres the edge reaches the shifted 18 m inside (24 m at most) and 10 m outside (16 m at most)
    assert!(
        (12.0..=24.5).contains(&(in_half / 0.5)),
        "{}",
        in_half / 0.5
    );
    assert!(
        (6.0..=16.5).contains(&(out_half / 0.5)),
        "{}",
        out_half / 0.5
    );
}

#[test]
fn a_fill_named_forest_edge_keeps_its_models_and_the_zones_apply() {
    let mut p = project();
    let mut f = override_fill("forest_edge", 2.0, 400.0);
    f.form = FillForm::Bush;
    f.models = BTreeMap::from([("dz\\plants\\bush\\b_corylusavellana_1f.p3d".to_owned(), 1.0)]);
    p.fills.push(f);
    let v = edge_veg(p, flat_sized(1000.0), |osm| {
        ground_rect(
            osm,
            2,
            &[("landuse", "farmland")],
            900.0,
            100.0,
            1000.0,
            900.0,
        );
    });
    let objects = v.run(0.0, 100.0, 1000.0, 900.0);
    let edge = of(&objects, "forest_edge");
    assert!(edge.len() > 100, "{} plants", edge.len());
    assert!(
        edge.iter()
            .all(|o| o.model.to_lowercase().contains("corylusavellana"))
    );
    // the zones: none on the farmland, none deeper than the edge reaches
    assert!(edge.iter().all(|o| o.x < 901.0));
    assert!(
        edge.iter()
            .all(|o| (-16.5..=24.5).contains(&plain_real_m(&v, o)))
    );
}

#[test]
fn edge_choices_are_the_same_cached_and_uncached() {
    // a village to the west, so that the fruit trees need the ring probe; osm leaf types and species of the forest
    let v = edge_veg(project(), flat_sized(1000.0), |osm| {
        ground_rect(
            osm,
            1,
            &[("landuse", "residential")],
            0.0,
            100.0,
            90.0,
            400.0,
        );
        osm.rect(
            2,
            &[("landuse", "forest"), ("leaf_type", "broadleaved")],
            100.0,
            500.0,
            900.0,
            900.0,
        );
    });
    let input = v.input();
    let presets = project_presets(&v.p);
    let edge = &presets["forest_edge"];
    let cache = ModelCache::new(&input);
    let mut fruit = 0;
    let mut chosen = 0;
    for i in 0..60 {
        for j in 0..30 {
            let at = (88.0 + 0.5 * f64::from(i), 120.0 + 25.0 * f64::from(j));
            for r in [0.01, 0.05, 0.1, 0.17, 0.3, 0.55, 0.8, 0.97] {
                let plain = choose_model(&input, edge, at, r);
                assert_eq!(
                    plain,
                    choose_model_with(&input, &cache, edge, at, r),
                    "{at:?} {r}"
                );
                if let Some(m) = plain {
                    chosen += 1;
                    fruit += usize::from(v.tags[&m].fruit);
                }
            }
        }
    }
    assert!(chosen > 5000, "{chosen} models chosen");
    assert!(fruit > 100, "{fruit} fruit trees chosen");
}

#[test]
fn a_crown_of_unknown_size_is_small_enough() {
    // without the crown radii every model counts as allowed: the edge has trees of the species the stand names, also
    // those whose models would have crowns above 5 m
    let mut v = plain_edge();
    v.crowns.clear();
    let objects = west_edge(&v);
    let trees: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .collect();
    assert!(trees.len() > 100, "{} edge trees", trees.len());
    let big = plain_edge();
    assert!(
        trees
            .iter()
            .any(|o| big.crowns.get(&o.model).is_some_and(|r| *r > 5.0)),
        "no tree of a large crown"
    );
}

#[test]
fn an_osm_leaf_type_limits_edge_trees_but_not_fruit_trees() {
    let v = tagged_forest(stand_project(0.0), &[("leaf_type", "needleleaved")]);
    let objects = v.run(40.0, 100.0, 255.0, 511.0);
    let trees: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && v.forest.signed_edge_m((o.x, o.y)) >= 1.5)
        .collect();
    assert!(trees.len() > 100, "{} edge trees", trees.len());
    let fruit = trees.iter().filter(|o| is_fruit(&v, o)).count();
    assert!(fruit > 0, "no fruit tree beside a needleleaved wood");
    // the other edge trees are conifers
    assert!(
        trees
            .iter()
            .filter(|o| !is_fruit(&v, o))
            .all(|o| v.tag(o).leaf == Leaf::Needleleaved),
        "a broadleaved edge tree beside a needleleaved wood: {:?}",
        trees
            .iter()
            .filter(|o| !is_fruit(&v, o) && v.tag(o).leaf != Leaf::Needleleaved)
            .map(|o| (&o.model, o.x, o.y))
            .collect::<Vec<_>>()
    );
}

/// A forest strip of `width_real` real metres (x from 500 on), 800 m long, between two farmlands; the seed of the
/// project is `seed`.
fn strip_veg(width_real: f64, seed: u64) -> Veg {
    let mut p = project();
    p.vegetation.seed = seed;
    let w = width_real * p.scale.horizontal;
    let (x0, x1) = (500.0, 500.0 + w);
    let mut osm = Osm::new(&p);
    ground_rect(
        &mut osm,
        1,
        &[("landuse", "farmland")],
        300.0,
        50.0,
        x0,
        950.0,
    );
    ground_rect(
        &mut osm,
        2,
        &[("landuse", "farmland")],
        x1,
        50.0,
        700.0,
        950.0,
    );
    Veg::new(
        p,
        Some(&move |x, y| {
            if inside(x, y, x0, x1, 100.0, 900.0) {
                10
            } else {
                30
            }
        }),
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    )
}

/// The trees of the forest and of its edge along the strip from y = 150 to 850: how many per 100 m of the strip and
/// the longest stretch of it (map metres) without one.
fn strip_trees(v: &Veg) -> (f64, f64) {
    strip_trees_of(v, &["forest", "forest_edge"])
}

/// [`strip_trees`] for the trees of the fills `families` only.
fn strip_trees_of(v: &Veg, families: &[&str]) -> (f64, f64) {
    let objects = v.run(400.0, 100.0, 700.0, 900.0);
    let mut ys: Vec<f64> = objects
        .iter()
        .filter(|o| {
            let n = o.id.feature.split([':', '/']).next().unwrap_or_default();
            families.contains(&n)
                && v.tag(o).kind == ModelKind::Tree
                && (480.0..560.0).contains(&o.x)
        })
        .map(|o| o.y)
        .filter(|y| (150.0..850.0).contains(y))
        .collect();
    ys.sort_by(f64::total_cmp);
    let mut longest = 0.0_f64;
    let mut last = 150.0;
    for y in ys.iter().copied().chain([850.0]) {
        longest = longest.max(y - last);
        last = y;
    }
    (ys.len() as f64 / 7.0, longest)
}

#[test]
fn a_narrow_wood_keeps_its_trees() {
    // strips of 12, 20 and 30 m real between farmland, five seeds each: the trees per 100 m of the strip and the
    // longest stretch without one (without the floor of design 9.9 the noise strips the narrow wood: 8 to 11 trees
    // per 100 m and 59 to 94 m without one at 12 m, 30 to 35 per 100 m at 30 m)
    for (width, least, longest) in [(12.0, 11.0, 40.0), (20.0, 21.5, 28.0), (30.0, 32.0, 20.0)] {
        for seed in 0..5 {
            let (per_100, run) = strip_trees(&strip_veg(width, seed));
            assert!(
                per_100 >= least,
                "{width} m, seed {seed}: {per_100} trees per 100 m"
            );
            assert!(
                run <= longest,
                "{width} m, seed {seed}: {run} m without a tree"
            );
        }
    }
}

#[test]
fn a_narrow_wood_has_trees_of_the_forest_itself() {
    // the edge zone shrinks with the wood (design 9.9): in a wood of 12 or 24 m real the forest's own trees stand
    // along its whole length, not only the small trees of the edge
    for (width, least, longest) in [(12.0, 3.5, 80.0), (16.0, 3.0, 95.0), (24.0, 3.0, 115.0)] {
        for seed in 0..5 {
            let (per_100, run) = strip_trees_of(&strip_veg(width, seed), &["forest"]);
            assert!(
                per_100 >= least,
                "{width} m, seed {seed}: {per_100} forest trees per 100 m"
            );
            assert!(
                run <= longest,
                "{width} m, seed {seed}: {run} m without a forest tree"
            );
        }
    }
}

/// A place beside the western outline (x = 100) where `ok` holds, found on a grid of 0.2 m by 3 m.
fn find_place(v: &Veg, ok: impl Fn(&VegetationInput<'_>, (f64, f64)) -> bool) -> (f64, f64) {
    let input = v.input();
    for iy in 0..200 {
        for ix in 0..300 {
            let at = (70.0 + f64::from(ix) * 0.2, 200.0 + f64::from(iy) * 3.0);
            if ok(&input, at) {
                return at;
            }
        }
    }
    panic!("no such place");
}

/// A place at the shifted distance `real_m` (within 0.03 m) from the outline, inside or outside the forest cells.
fn place_at_distance(v: &Veg, real_m: f64, inside: bool) -> (f64, f64) {
    find_place(v, |input, at| {
        (edge_real_m(input, at) - real_m).abs() < 0.03
            && (input.forest.signed_edge_m(at) >= 0.0) == inside
    })
}

#[test]
fn the_shares_follow_the_shifted_distance() {
    let v = plain(project(), Some(&forest_cover));
    let input = v.input();
    let full = share_at(&input, "forest", (500.0, 500.0));
    assert!(full > 0.99, "{full}");
    // the forest: nothing up to 10 m real, linear to the full share at 18 m
    for (real_m, share) in [(5.0, 0.0), (9.9, 0.0), (14.0, 0.5), (17.0, 0.875)] {
        let at = place_at_distance(&v, real_m, true);
        let got = share_at(&input, "forest", at);
        assert!(
            (got - share * full).abs() < 0.02,
            "forest at {real_m} m: {got}"
        );
    }
    // the edge and the undergrowth: all of it up to 10 m inside, linear to 0 at 18 m
    for (real_m, share) in [(5.0, 1.0), (9.9, 1.0), (14.0, 0.5), (17.0, 0.125)] {
        let at = place_at_distance(&v, real_m, true);
        let got = share_at(&input, "forest_edge", at);
        assert!(
            (got - share * full).abs() < 0.02,
            "edge at {real_m} m: {got}"
        );
        assert!(
            share_at(&input, "undergrowth", at) > 0.99,
            "undergrowth at {real_m} m"
        );
    }
    // outside the outline the hedge grows in clumps, from 0 at 10 m outside to 1 at the outline
    let seed = v.p.vegetation.seed;
    for (real_m, share) in [(-5.0, 0.5), (-9.0, 0.1), (-1.0, 0.9)] {
        let at = find_place(&v, |input, at| {
            (edge_real_m(input, at) - real_m).abs() < 0.03
                && input.forest.signed_edge_m(at) < 0.0
                && in_edge_clump(seed, &input.project.scale, at)
        });
        let got = share_at(&input, "forest_edge", at);
        assert!(
            (got - share * full).abs() < 0.02,
            "hedge at {real_m} m: {got}"
        );
        assert!(
            share_at(&input, "undergrowth", at) < 0.01,
            "undergrowth outside"
        );
    }
    let bare = find_place(&v, |input, at| {
        (-8.0..-1.0).contains(&edge_real_m(input, at))
            && input.forest.signed_edge_m(at) < 0.0
            && !in_edge_clump(seed, &input.project.scale, at)
    });
    assert!(
        share_at(&input, "forest_edge", bare) < 0.01,
        "a hedge between clumps"
    );
    // the undergrowth follows the shifted outline, not the plain one: it reaches outside the cells where the
    // noise moves the outline out
    let out = find_place(&v, |input, at| {
        input.forest.signed_edge_m(at) < -0.5 && edge_real_m(input, at) > 0.5
    });
    assert!(share_at(&input, "undergrowth", out) > 0.99, "{out:?}");
    // and it stops where the noise moves the outline in (the cells' own edge inside keeps the floor, so only
    // outside the cells)
    let off = find_place(&v, |input, at| {
        input.forest.signed_edge_m(at) < -0.5 && edge_real_m(input, at) < -0.5
    });
    assert!(share_at(&input, "undergrowth", off) < 0.01, "{off:?}");
}

#[test]
fn the_edge_varies_with_the_density_of_the_map() {
    let mut p = project();
    p.vegetation.density_variation = 0.5;
    let v = plain(p, Some(&forest_cover));
    let flat = plain(project(), Some(&forest_cover));
    let (input, flat_input) = (v.input(), flat.input());
    let mut seen = Vec::new();
    for real_m in [5.0, 14.0] {
        for i in 0..6 {
            let at = find_place(&v, |input, at| {
                (edge_real_m(input, at) - real_m).abs() < 0.03
                    && input.forest.signed_edge_m(at) >= 0.0
                    && at.1 > 200.0 + f64::from(i) * 100.0
            });
            let factor = naves_core::vegetation::bands::density_variation_factor(
                v.p.vegetation.seed,
                &v.p.scale,
                0.5,
                at,
            );
            let (varied, plain_share) = (
                share_at(&input, "forest_edge", at),
                share_at(&flat_input, "forest_edge", at),
            );
            assert!((varied - plain_share * factor).abs() < 1e-9, "{at:?}");
            // the undergrowth too
            assert!(
                (share_at(&input, "undergrowth", at)
                    - share_at(&flat_input, "undergrowth", at) * factor)
                    .abs()
                    < 1e-9,
                "{at:?}"
            );
            seen.push(factor);
        }
    }
    assert!(
        seen.iter().copied().fold(f64::MIN, f64::max)
            - seen.iter().copied().fold(f64::MAX, f64::min)
            > 0.2,
        "the density does not vary: {seen:?}"
    );
}

#[test]
fn edge_trees_take_the_species_of_the_stand_weights() {
    // an area that names oak: the edge trees (but the fruit trees) are oaks
    let v = tagged_forest(stand_project(0.0), &[("species", "Quercus robur")]);
    let objects = v.run(40.0, 100.0, 255.0, 511.0);
    let trees: Vec<_> = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| {
            v.tag(o).kind == ModelKind::Tree
                && !is_fruit(&v, o)
                && v.forest.signed_edge_m((o.x, o.y)) >= 1.5
        })
        .collect();
    assert!(trees.len() > 100, "{} edge trees", trees.len());
    let oaks = trees
        .iter()
        .filter(|o| v.tag(o).species.starts_with("quercus"))
        .count();
    assert!(
        oaks as f64 >= 0.85 * trees.len() as f64,
        "{oaks} of {} edge trees are oaks",
        trees.len()
    );
}

#[test]
fn a_dense_stand_keeps_its_conifers_at_the_edge() {
    let v = Veg::new(
        mixed_forest_project(),
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(1000.0, 0.6),
    );
    let objects = v.run(40.0, 300.0, 255.0, 900.0);
    let (mut in_stands, mut elsewhere) = (Vec::new(), Vec::new());
    for o in of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && v.forest.signed_edge_m((o.x, o.y)) >= 1.5)
    {
        let (zone, stand) = in_stand_zone(&v, 1500.0, (o.x, o.y));
        if zone && stand {
            in_stands.push(o);
        } else if zone {
            elsewhere.push(o);
        }
    }
    assert!(
        in_stands.len() > 10,
        "{} edge trees in stands",
        in_stands.len()
    );
    assert!(
        in_stands
            .iter()
            .all(|o| v.tag(o).leaf == Leaf::Needleleaved),
        "a broadleaved edge tree in a stand"
    );
    assert!(
        elsewhere.iter().any(|o| v.tag(o).leaf == Leaf::Broadleaved),
        "the edge outside the stands has no broadleaved tree"
    );
}

#[test]
fn fruit_trees_ask_for_settlements_up_to_300_m_real() {
    // a wood from x = 400 on; settlement ground in a band 150 m (300 m real) to the west of its outline, or two
    // thin bands at 125 m and 175 m (250 and 350 m real), which the rings of 100, 200 and 300 m miss
    let share_for = |bands: &[(f64, f64)]| {
        let mut p = project();
        p.vegetation.seed = 7;
        let mut osm = Osm::new(&p);
        for (i, (x0, x1)) in bands.iter().enumerate() {
            ground_rect(
                &mut osm,
                i64::try_from(i).unwrap() + 1,
                &[("landuse", "residential")],
                *x0,
                50.0,
                *x1,
                950.0,
            );
        }
        let v = Veg::new(
            p,
            Some(&|x, y| {
                if inside(x, y, 400.0, 900.0, 100.0, 900.0) {
                    10
                } else {
                    30
                }
            }),
            osm.data,
            Surroundings::default(),
            flat_sized(1000.0),
        );
        let objects = v.run(340.0, 100.0, 460.0, 900.0);
        fruit_share(&v, &objects, |o| {
            (380.0..420.0).contains(&o.x) && (200.0..800.0).contains(&o.y)
        })
    };
    let (near, n) = share_for(&[(230.0, 270.0)]);
    assert!(n > 100, "{n} edge trees");
    assert!((0.13..=0.27).contains(&near), "{near} of {n} at 300 m real");
    let (far, n) = share_for(&[(272.0, 278.0), (222.0, 228.0)]);
    assert!(n > 100, "{n} edge trees");
    assert!(far <= 0.10, "{far} of {n} at 250 and 350 m real");
}

#[test]
fn no_hedge_grows_on_scrub() {
    // scrub has its own fill: a scrub area beside the forest gets none of the forest's edge plants outside the cells
    let v = edge_veg(project(), flat_sized(1000.0), |osm| {
        ground_rect(osm, 1, &[("natural", "scrub")], 40.0, 300.0, 100.0, 700.0);
    });
    assert_eq!(v.surfaces.at(70.0, 500.0), SurfaceClass::Scrub);
    let objects = v.run(0.0, 100.0, 255.0, 899.0);
    let outside = |o: &&&GeneratedObject| v.forest.signed_edge_m((o.x, o.y)) < 0.0;
    let on_scrub = |o: &&&GeneratedObject| v.surfaces.at(o.x, o.y) == SurfaceClass::Scrub;
    for family in ["forest_edge", "undergrowth", "forest"] {
        let plants = of(&objects, family);
        assert!(
            plants.iter().filter(outside).filter(on_scrub).count() == 0,
            "{family} plants on scrub"
        );
    }
    // beside the scrub the hedge grows
    let hedge = of(&objects, "forest_edge")
        .into_iter()
        .filter(|o| (o.y < 290.0 || o.y > 710.0) && v.forest.signed_edge_m((o.x, o.y)) < 0.0)
        .count();
    assert!(hedge > 5, "{hedge} hedge plants beside the scrub");
}

#[test]
fn the_smallest_crowns_are_the_same_cached_and_uncached() {
    // every crown above 5 m: the edge falls back to the smallest crown of the band, from the cache or computed
    let mut v = plain_edge();
    // the bigger the size class the smaller the crown, so that the cap on the size decides which models are smallest
    let sizes: Vec<(String, u8)> = v.tags.iter().map(|(m, t)| (m.clone(), t.size)).collect();
    for (m, size) in sizes {
        v.crowns.insert(m, 10.0 - f64::from(size));
    }
    let input = v.input();
    let presets = project_presets(&v.p);
    let edge = &presets["forest_edge"];
    let cache = ModelCache::new(&input);
    let mut smallest = 0;
    for i in 0..40 {
        for j in 0..20 {
            let at = (90.0 + 0.7 * f64::from(i), 120.0 + 35.0 * f64::from(j));
            for r in [0.2, 0.4, 0.6, 0.75, 0.9, 0.99] {
                let plain = choose_model(&input, edge, at, r);
                assert_eq!(
                    plain,
                    choose_model_with(&input, &cache, edge, at, r),
                    "{at:?} {r}"
                );
                smallest += usize::from(plain.is_some());
            }
        }
    }
    assert!(smallest > 3000, "{smallest} models chosen");
}

#[test]
fn the_middle_of_a_narrow_wood_is_forest_whatever_the_noise() {
    // the stretch applies to the plain distance and the shift comes after it (design 9.9): the middle of a wood of
    // 16 to 24 m real is at 18 m shifted by at most 6 m, so never under 12 m (the forest starts at 10 m)
    for width in [16.0, 20.0, 24.0] {
        for seed in 0..5 {
            let v = strip_veg(width, seed);
            let input = v.input();
            let x = 500.0 + width * v.p.scale.horizontal / 2.0;
            let least = (0..250)
                .map(|i| edge_real_m(&input, (x, 200.0 + f64::from(i) * 2.4)))
                .fold(f64::INFINITY, f64::min);
            assert!(
                least >= 11.5,
                "{width} m, seed {seed}: the middle is {least} m in"
            );
        }
    }
}

#[test]
fn a_straight_outline_at_any_angle_is_no_narrow_wood() {
    // a large wood turned by 22.5 degrees (the worst angle for eight directions): along its straight edges the
    // shifted distance is the plain one plus the shift, floored at 4 m, with no stretch
    let (cos, sin) = (0.923_879_532_5, 0.382_683_432_4);
    let half = 350.0;
    let proj = project();
    let mut osm = Osm::new(&proj);
    let corners: Vec<(f64, f64)> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .iter()
        .map(|(u, w)| {
            let (u, w) = (u * half, w * half);
            (500.0 + cos * u - sin * w, 500.0 + sin * u + cos * w)
        })
        .collect();
    osm.way(1, &[("landuse", "forest")], &corners, true);
    let v = Veg::new(
        proj,
        None,
        osm.data,
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let input = v.input();
    let h = v.p.scale.horizontal;
    let mut checked = 0;
    // along the edge w = -half (the bottom one in the turned frame), 250 m of it, at 0.3 to 16 m real inside
    for i in 0..50 {
        for depth in [0.6, 2.0, 5.0, 9.0, 13.0, 16.0] {
            let (u, w) = (-125.0 + f64::from(i) * 5.0, -half + depth * h);
            let at = (500.0 + cos * u - sin * w, 500.0 + sin * u + cos * w);
            let plain_m = v.forest.signed_edge_m(at) / h;
            if plain_m < 0.5 {
                continue;
            }
            let shift = naves_core::vegetation::bands::edge_shift_real_m(
                v.p.vegetation.seed,
                &v.p.scale,
                at,
            );
            let want = (plain_m + shift).max(plain_m.min(4.0));
            assert!(
                (edge_real_m(&input, at) - want).abs() < 1e-9,
                "{at:?}: {} against {want}",
                edge_real_m(&input, at)
            );
            checked += 1;
        }
    }
    assert!(checked > 200, "{checked} places checked");
}

#[test]
fn a_stand_keeps_its_main_species_where_the_size_cap_is_lower() {
    // earthwork of 2 m allows trees of sizes 1 and 2 only (design 9.4): the species are still drawn from the whole
    // list, so a stand does not change its main species there; only a species with no model of size 1 or 2 falls
    // back to another
    let code: &dyn Fn(f64, f64) -> u8 = &forest_cover;
    // the band's trees are oak, spruce and beech; every oak model is of size 3, so that oak has none under a cap of 2
    let mut p = project();
    one_band(
        &mut p,
        1500.0,
        0.5,
        &[("quercus", 40.0), ("picea", 30.0), ("fagus", 30.0)],
    );
    let mut free = Veg::new(
        p.clone(),
        Some(code),
        OsmData::default(),
        Surroundings::default(),
        flat_sized(1000.0),
    );
    let mut capped = Veg::with_base(
        p,
        Some(code),
        OsmData::default(),
        Surroundings::default(),
        flat_sized_at(1000.0, 102.0),
        &flat_sized(1000.0),
    );
    for v in [&mut free, &mut capped] {
        for t in v
            .tags
            .values_mut()
            .filter(|t| t.species.starts_with("quercus"))
        {
            t.size = 3;
        }
    }
    let small_species: std::collections::BTreeSet<&str> = free
        .tags
        .values()
        .filter(|t| t.kind == ModelKind::Tree && t.variant.is_none() && t.size <= 2)
        .map(|t| t.species.as_str())
        .collect();
    let (a, b) = (free.input(), capped.input());
    let preset = project_presets(&free.p)["forest"].clone();
    let (mut same, mut differ, mut lost) = (0, 0, 0);
    for i in 0..80 {
        for j in 0..40 {
            let at = (150.0 + 9.0 * f64::from(i), 150.0 + 18.0 * f64::from(j));
            let r = (f64::from(i * 40 + j) * 0.618_033_988_749_894_9).fract();
            let (Some(m1), Some(m2)) = (
                choose_model(&a, &preset, at, r),
                choose_model(&b, &preset, at, r),
            ) else {
                continue;
            };
            let (s1, s2) = (&free.tag_of(&m1).species, &capped.tag_of(&m2).species);
            if !small_species.contains(s1.as_str()) {
                lost += 1;
            } else if s1 == s2 {
                same += 1;
            } else {
                differ += 1;
            }
        }
    }
    assert!(same > 1000, "{same} draws compared");
    assert_eq!(
        differ, 0,
        "{differ} draws changed the species ({lost} lost, {same} same)"
    );
}

#[test]
fn a_name_of_a_letter_or_two_names_no_species() {
    // `P` would match every species that starts with it (picea, pinus, populus, prunus): it is no name, and the
    // genus is used instead where the species gives none
    assert_eq!(osm_species(&tags(&[("species", "P")])).len(), 0);
    assert_eq!(osm_species(&tags(&[("genus", "Qu")])).len(), 0);
    assert_eq!(
        osm_species(&tags(&[("species", "P"), ("genus", "Fagus")])),
        ["fagus"]
    );
    assert_eq!(osm_species(&tags(&[("genus", "Acer")])), ["acer"]);
}

// ---- the floor follows the stand (design 9.9) ----

/// The ground of `v` with the forest floor painted.
fn floor_of(v: &Veg) -> SurfaceGrid {
    let mut surfaces = v.surfaces.clone();
    paint_forest_floor(&mut surfaces, &floor_input(v));
    surfaces
}

fn floor_input(v: &Veg) -> FloorInput<'_> {
    FloorInput {
        project: &v.p,
        forest: &v.forest,
        bands: &v.bands,
        heightmap: &v.hm,
        tags: &v.tags,
        named_tags: &v.named_tags,
    }
}

/// The centres of the cells of the ground grid.
fn cell_centres(surfaces: &SurfaceGrid) -> impl Iterator<Item = (f64, f64)> + '_ {
    let at = |i: u32| (f64::from(i) + 0.5) * surfaces.cell_m;
    (0..surfaces.size).flat_map(move |row| (0..surfaces.size).map(move |col| (at(col), at(row))))
}

/// The numbers of deciduous and conifer floor cells well inside the 100 to 900 m square (the cells at the outline of
/// an OpenStreetMap area of that square may lie outside it).
fn floors(surfaces: &SurfaceGrid) -> (usize, usize) {
    cell_centres(surfaces)
        .filter(|&(x, y)| inside(x, y, 110.0, 890.0, 110.0, 890.0))
        .fold((0, 0), |(d, c), at| match surfaces.at(at.0, at.1) {
            SurfaceClass::ForestDeciduous => (d + 1, c),
            SurfaceClass::ForestConifer => (d, c + 1),
            _ => (d, c),
        })
}

/// A forest on the whole 100 to 900 m square with one band of these trees.
fn one_band_forest(broadleaved: f64, trees: &[(&str, f64)], extra: &[(&str, &str)]) -> Veg {
    let mut p = project();
    one_band(&mut p, 1500.0, broadleaved, trees);
    tagged_forest(p, extra)
}

#[test]
fn the_floor_of_a_monoculture_follows_its_species_not_the_band() {
    for (broadleaved, species, conifer) in [
        (0.6, "picea", true),
        (0.6, "larix", true),
        (0.2, "fagus", false),
    ] {
        let v = one_band_forest(broadleaved, &[(species, 1.0)], &[]);
        let (deciduous, needles) = floors(&floor_of(&v));
        let (wanted, other) = if conifer {
            (needles, deciduous)
        } else {
            (deciduous, needles)
        };
        assert!(wanted > 100_000, "{species}: {wanted} cells");
        assert_eq!(other, 0, "{species} in a band with {broadleaved}");
    }
}

#[test]
fn the_floor_of_every_stand_agrees_with_most_of_its_trees() {
    let mut p = project();
    one_band(
        &mut p,
        1500.0,
        0.6,
        &[
            ("picea", 40.0),
            ("fagus", 35.0),
            ("pinus", 15.0),
            ("quercus", 10.0),
        ],
    );
    let v = plain(p, Some(&forest_cover));
    let surfaces = floor_of(&v);
    let key = |at: (f64, f64)| stand_at(v.p.vegetation.seed, &v.p.scale, v.forest.wood(at), at).key;
    // per stand the trees by leaf type (broadleaved, needleleaved)
    let mut trees: BTreeMap<u64, (usize, usize)> = BTreeMap::new();
    let objects = v.run(0.0, 0.0, 1000.0, 1000.0);
    for o in of(&objects, "forest") {
        let t = v.tag(o);
        if t.kind == ModelKind::Tree {
            let n = trees.entry(key((o.x, o.y))).or_default();
            if t.leaf == Leaf::Broadleaved {
                n.0 += 1;
            } else {
                n.1 += 1;
            }
        }
    }
    // one floor per stand (flat ground, one band)
    let mut floor: BTreeMap<u64, SurfaceClass> = BTreeMap::new();
    for at in cell_centres(&surfaces) {
        let class = surfaces.at(at.0, at.1);
        if matches!(
            class,
            SurfaceClass::ForestDeciduous | SurfaceClass::ForestConifer
        ) {
            let first = *floor.entry(key(at)).or_insert(class);
            assert_eq!(first, class, "two floors in one stand at {at:?}");
        }
    }
    let (mut stands, mut agree, mut deciduous, mut conifer) = (0, 0, 0, 0);
    let (mut clear, mut clear_agree) = (0, 0);
    for (k, &(broad, needle)) in &trees {
        let total = broad + needle;
        let (Some(&class), true) = (floor.get(k), total >= 20) else {
            continue;
        };
        stands += 1;
        let wanted = if broad > needle {
            SurfaceClass::ForestDeciduous
        } else {
            SurfaceClass::ForestConifer
        };
        if class == SurfaceClass::ForestDeciduous {
            deciduous += 1;
        } else {
            conifer += 1;
        }
        agree += usize::from(class == wanted);
        // a stand with at least 65 % of one leaf type
        if 20 * broad.max(needle) >= 13 * total {
            clear += 1;
            clear_agree += usize::from(class == wanted);
        }
    }
    assert!(
        stands > 40 && deciduous > 5 && conifer > 5,
        "{stands} {deciduous} {conifer}"
    );
    // (measured when written: 80 of 81 stands, 50 of 50 clear ones)
    assert_eq!(clear_agree, clear, "a clear stand has the other floor");
    assert!(10 * agree >= 9 * stands, "{agree} of {stands}");
}

#[test]
fn leaf_type_and_species_of_openstreetmap_decide_the_floor() {
    // the leaf type wins over the stand
    let v = one_band_forest(0.2, &[("picea", 1.0)], &[("leaf_type", "broadleaved")]);
    assert_eq!(floors(&floor_of(&v)).1, 0);
    let v = one_band_forest(0.8, &[("fagus", 1.0)], &[("leaf_type", "needleleaved")]);
    assert_eq!(floors(&floor_of(&v)).0, 0);
    // the species tag makes the stands of its species
    let v = one_band_forest(0.8, &[("fagus", 1.0)], &[("species", "Picea abies")]);
    let (deciduous, conifer) = floors(&floor_of(&v));
    assert!(deciduous == 0 && conifer > 100_000, "{deciduous} {conifer}");
    let v = one_band_forest(0.2, &[("picea", 1.0)], &[("genus", "Fagus")]);
    let (deciduous, conifer) = floors(&floor_of(&v));
    assert!(conifer == 0 && deciduous > 100_000, "{deciduous} {conifer}");
}

#[test]
fn an_edited_cell_keeps_its_ground() {
    let mut v = one_band_forest(0.6, &[("picea", 1.0)], &[]);
    let edited = v.surfaces.cell_index(500, 500).unwrap();
    v.surfaces.set_class(edited, SurfaceClass::Rock);
    v.surfaces.mark_edited(edited);
    assert_eq!(floor_of(&v).class_of(edited), Some(SurfaceClass::Rock));
}

#[test]
fn a_prefix_of_both_leaf_types_leaves_the_floor_to_the_band() {
    // "p" is spruce, pine, poplar and more: its leaf type is unknown
    for (broadleaved, conifer) in [(0.6, false), (0.4, true)] {
        let v = one_band_forest(broadleaved, &[("p", 1.0)], &[]);
        let (deciduous, needles) = floors(&floor_of(&v));
        assert_eq!(
            if conifer { deciduous } else { needles },
            0,
            "{broadleaved}: {deciduous} {needles}"
        );
    }
}

#[test]
fn a_dense_stand_has_the_conifer_floor() {
    // 1000 m at y = 0 to 1600 m at y = 1000, as `a_stand_holds_conifers_only`; beech only, so that only the dense
    // stands can give the conifer floor
    let mut p = project();
    one_band(&mut p, 1500.0, 0.5, &[("fagus", 80.0), ("picea", 1.0)]);
    let v = Veg::new(
        p,
        Some(&forest_cover),
        OsmData::default(),
        Surroundings::default(),
        northward(1000.0, 0.6),
    );
    let surfaces = floor_of(&v);
    let (mut dense, mut open_deciduous) = (0, 0);
    for at in cell_centres(&surfaces) {
        if !v.forest.is_forest(at) {
            continue;
        }
        let (zone, stand) = in_stand_zone(&v, 1500.0, at);
        if zone && stand {
            assert_eq!(
                surfaces.at(at.0, at.1),
                SurfaceClass::ForestConifer,
                "{at:?}"
            );
            dense += 1;
        } else if surfaces.at(at.0, at.1) == SurfaceClass::ForestDeciduous {
            open_deciduous += 1;
        }
    }
    assert!(
        dense > 1000 && open_deciduous > 1000,
        "{dense} {open_deciduous}"
    );
}

#[test]
fn a_fill_of_the_forest_in_the_project_keeps_the_band_rule() {
    let mut p = project();
    one_band(&mut p, 1500.0, 0.6, &[("picea", 1.0)]);
    p.fills.push(override_fill("forest", 4.5, 250.0));
    let v = plain(p, Some(&forest_cover));
    let (deciduous, conifer) = floors(&floor_of(&v));
    assert!(conifer == 0 && deciduous > 100_000, "{deciduous} {conifer}");
}

// --- no crown over a power line (power line design 5.7) ---------------------------------------------------------

/// A forest with a small line through it; `air` is the air its strip asks for, and `poles` are kept by their feet.
fn forest_with_a_line(air: Option<f64>, poles: &[f64]) -> Veg {
    let strip = |kind, line, trees_m, bushes_m, way, crown_air_m| KeptShape {
        kind,
        outline: Outline::Strip { line, half_m: 0.0 },
        trees_m,
        bushes_m,
        way,
        crown_air_m,
    };
    let mut kept = vec![strip(
        KeepKind::MinorPowerLine,
        vec![(0.0, 500.0), (1000.0, 500.0)],
        4.0,
        0.0,
        Some(77),
        air,
    )];
    kept.extend(
        poles
            .iter()
            .map(|&x| strip(KeepKind::PowerPole, vec![(x, 500.0)], 1.0, 1.0, None, None)),
    );
    let surr = Surroundings {
        lines: Vec::new(),
        kept,
    };
    Veg::new(
        project(),
        Some(&|x, y| {
            if inside(x, y, 100.0, 900.0, 100.0, 900.0) {
                10
            } else {
                30
            }
        }),
        OsmData::default(),
        surr,
        flat_sized(1000.0),
    )
}

/// How far from a small line a tree has to stand: the air and its crown, which counts as 9.5 m at most (the test's
/// oaks are wider than any real crown).
fn air_needed(v: &Veg, o: &GeneratedObject) -> f64 {
    crown_of(v, o).min(9.5) + 2.5
}

/// The trees (by their tags) near the line.
fn trees_near(v: &Veg, objects: &[GeneratedObject], within: f64) -> Vec<GeneratedObject> {
    objects
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree && (o.y - 500.0).abs() < within)
        .cloned()
        .collect()
}

#[test]
fn no_crown_hangs_over_a_power_line() {
    let v = forest_with_a_line(Some(2.5), &[]);
    let objects = v.run(256.0, 400.0, 511.0, 600.0);
    let near = trees_near(&v, &objects, 15.0);
    assert!(near.len() > 50, "{}", near.len());
    for o in &near {
        let d = (o.y - 500.0).abs();
        let want = air_needed(&v, o);
        assert!(d >= want - 1.0e-6, "{} at {d} m, needs {want}", o.model);
        assert!(d >= 4.0 - 1.0e-6);
    }
    // small crowns still come near: the strip is no wider than it must be
    assert!(near.iter().any(|o| (o.y - 500.0).abs() < 6.0));
}

#[test]
fn the_crown_rule_moves_no_other_tree() {
    let without = forest_with_a_line(None, &[]);
    let with = forest_with_a_line(Some(2.5), &[]);
    let before = without.run(256.0, 400.0, 511.0, 600.0);
    let after = with.run(256.0, 400.0, 511.0, 600.0);
    let expected: Vec<GeneratedObject> = before
        .iter()
        .filter(|o| {
            without.tag(o).kind != ModelKind::Tree || (o.y - 500.0).abs() >= air_needed(&without, o)
        })
        .cloned()
        .collect();
    assert!(expected.len() < before.len(), "the rule drops some trees");
    assert_eq!(after, expected);
}

#[test]
fn bushes_stay_under_the_line() {
    let poles: Vec<f64> = (0..80).map(|i| 110.0 + 10.0 * f64::from(i)).collect();
    let v = forest_with_a_line(Some(2.5), &poles);
    let objects = v.run(256.0, 400.0, 511.0, 600.0);
    let under: Vec<_> = objects
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Bush && (o.y - 500.0).abs() < 4.0)
        .collect();
    assert!(under.len() >= 20, "{} bushes under the line", under.len());
    assert_ne!(of(&objects, "corridor_scrub").len(), 0);
    for o in &objects {
        for &x in &poles {
            assert!(
                (o.x - x).hypot(o.y - 500.0) >= 1.0 - 1.0e-6,
                "{} at a pole",
                o.model
            );
        }
    }
}

/// What places a plant and what it is, by its id.
fn by_id(objects: &[GeneratedObject]) -> BTreeMap<String, String> {
    objects
        .iter()
        .map(|o| {
            let what = format!(
                "{} {:.3} {:.3} {:.4} {:.4}",
                o.model, o.x, o.y, o.yaw, o.scale
            );
            (o.id.to_string(), what)
        })
        .collect()
}

/// The scrub of the strips of `v` when its kept shapes are `kept`.
fn corridor_of(v: &mut Veg, kept: Vec<KeptShape>) -> Vec<GeneratedObject> {
    v.surr.kept = kept;
    v.mask = ExclusionMask::new(&v.surr, 1000.0);
    let objects = v.run(256.0, 400.0, 767.0, 600.0);
    of(&objects, "corridor_scrub")
        .into_iter()
        .cloned()
        .collect()
}

#[test]
fn a_cut_strip_grows_the_plants_of_the_whole_one() {
    let mut v = forest_with_a_line(None, &[]);
    let whole = v.surr.kept[0].clone();
    let piece = |from: f64, to: f64| KeptShape {
        outline: Outline::Strip {
            line: vec![(from, 500.0), (to, 500.0)],
            half_m: 0.0,
        },
        ..whole.clone()
    };
    let one = corridor_of(&mut v, vec![whole.clone()]);
    assert!(one.len() > 50, "{}", one.len());
    for cut in [
        vec![piece(0.0, 437.0), piece(437.0, 1000.0)],
        vec![piece(437.0, 1000.0), piece(0.0, 437.0)],
        vec![piece(0.0, 600.0), piece(400.0, 1000.0)],
    ] {
        let two = corridor_of(&mut v, cut);
        assert_eq!(by_id(&two).len(), two.len(), "an id twice");
        assert_eq!(by_id(&two), by_id(&one));
    }
}

#[test]
fn a_joined_line_keeps_its_scrub() {
    let mut v = forest_with_a_line(None, &[]);
    let mut data = OsmData::default();
    let mut node = |id: i64, x: f64| {
        let (lat, lon) = v.frame.to_geo(x, 500.0).unwrap();
        data.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
    };
    for (id, x) in [(1, 150.0), (2, 390.0), (3, 610.0), (4, 850.0)] {
        node(id, x);
    }
    for (way, nodes) in [(10, [1, 2]), (11, [2, 3]), (12, [3, 4])] {
        data.ways.insert(
            way,
            Way {
                id: way,
                nodes: nodes.to_vec(),
                tags: tags(&[("power", "minor_line")]),
            },
        );
    }
    let osm = osm_surroundings(&data, &OsmLand::default(), &v.frame, &v.p.scale, false);
    let net = place_poles(
        &power_lines(&data, &v.frame),
        &PoleGround {
            surroundings: &osm,
            heightmap: &v.hm,
            map_size_m: 1000.0,
            scale_h: v.p.scale.horizontal,
        },
    );
    let mut built = osm.clone();
    power_surroundings(&mut built, &net);
    let before = by_id(&corridor_of(&mut v, osm.kept));
    let after = by_id(&corridor_of(&mut v, built.kept));
    assert!(before.len() > 50, "{}", before.len());
    for way in [10, 11, 12] {
        let name = format!("corridor_scrub/way/{way}:");
        assert!(after.keys().any(|id| id.contains(&name)), "no {name}");
    }
    // the line is straight and every span is wired: the same ground. A plant there keeps its id; only those at the
    // foot of a pole and trees under the wires go
    for (id, what) in &after {
        assert_eq!(before.get(id), Some(what), "{id}");
    }
    let gone: Vec<&String> = before
        .keys()
        .filter(|id| !after.contains_key(*id))
        .collect();
    assert!(
        gone.len() * 5 < before.len(),
        "{} of {}",
        gone.len(),
        before.len()
    );
}

/// The plants of `v` without and with a crown rule on lines every 40 m: the trees of `preset` obey it, and no other
/// plant moves.
fn crown_rule_holds_for(mut v: Veg, preset: &str) {
    let mut run = |air: Option<f64>| {
        v.surr.kept = (0..24)
            .map(|i| KeptShape {
                kind: KeepKind::MinorPowerLine,
                outline: Outline::Strip {
                    line: vec![
                        (0.0, 30.0 + 40.0 * f64::from(i)),
                        (1000.0, 30.0 + 40.0 * f64::from(i)),
                    ],
                    half_m: 0.0,
                },
                trees_m: 0.0,
                bushes_m: 0.0,
                way: Some(i64::from(i)),
                crown_air_m: air,
            })
            .collect();
        v.mask = ExclusionMask::new(&v.surr, 1000.0);
        corner(&v)
    };
    let before = run(None);
    let after = run(Some(2.5));
    let off = |o: &GeneratedObject| {
        (0..24)
            .map(|i| (o.y - 30.0 - 40.0 * f64::from(i)).abs())
            .fold(f64::MAX, f64::min)
    };
    let keeps =
        |o: &GeneratedObject| v.tag(o).kind != ModelKind::Tree || off(o) >= air_needed(&v, o);
    let expected: Vec<_> = before.iter().filter(|o| keeps(o)).cloned().collect();
    let dropped = of(&before, preset)
        .into_iter()
        .filter(|o| !keeps(o))
        .count();
    assert!(dropped > 0, "no tree of {preset} near a line");
    assert_eq!(after, expected);
}

#[test]
fn the_crown_rule_takes_belt_pines() {
    crown_rule_holds_for(
        forest_on(northward(2150.0, 0.0)).without_belt_plants(),
        "dwarf_pine",
    );
}

#[test]
fn the_crown_rule_takes_edge_trees() {
    crown_rule_holds_for(plain(project(), Some(&forest_cover)), "forest_edge");
}

#[test]
fn the_crown_rule_takes_scrub_trees() {
    crown_rule_holds_for(scrub_on(northward(900.0, 0.3)), "scrub");
}

#[test]
fn a_species_without_a_smaller_model_stays_big_until_250_m_below_the_line() {
    // black poplars come in size 3 only; the tree line of the bands is at 2000 m
    let trees = |real_m: f32| {
        let mut v = tagged_forest(stand_project(0.5), &[("species", "Populus nigra")]);
        v.hm = flat_sized(1000.0);
        v.hm.h.iter_mut().for_each(|h| *h = real_m);
        let objects = v.run(300.0, 300.0, 700.0, 700.0);
        let trees = forest_trees(&objects, 300.0, 700.0);
        assert!(trees.len() > 200, "{} trees at {real_m} m", trees.len());
        (
            species_share(&v, &trees, "populusnigra"),
            trees.iter().filter(|o| v.tag(o).size == 3).count(),
        )
    };
    let (far, _) = trees(700.0);
    assert!(far > 0.7, "{far}");
    // 525 m below the line, where half of the big trees of other species become middle ones
    let (half, _) = trees(1475.0);
    assert!((half - far).abs() < 0.05, "{half} instead of {far}");
    // 175 m below it no big tree stands, whatever the species
    assert_eq!(trees(1825.0).1, 0);
}

/// Without a `leaf_type` the conifer share comes from the species weights of the stand, and from the broadleaved
/// share of the band where the species say nothing.
#[test]
fn the_conifer_share_without_a_leaf_type() {
    // (broadleaved of the band, its only species, the share)
    for (broadleaved, species, share) in [
        (0.6, "picea", 1.0),
        (0.2, "fagus", 0.0),
        // "p" is spruce, pine, poplar and more: its leaf type is unknown
        (0.7, "p", 0.3),
        (0.4, "p", 0.6),
    ] {
        let v = one_band_forest(broadleaved, &[(species, 1.0)], &[]);
        let input = floor_input(&v);
        let shares = conifer_shares(&input);
        for at in [(200.0, 200.0), (500.0, 500.0), (800.0, 300.0)] {
            let found = shares(at);
            assert!(
                (found - share).abs() < 1e-9,
                "{species} in a band with {broadleaved}: {found} at {at:?}"
            );
        }
    }
}

/// The models of a `[[fill]]` of `forest` are planted whatever OpenStreetMap and the band say, so they give the share.
#[test]
fn the_conifer_share_of_a_forest_with_models_of_its_own() {
    for (weights, share) in [((1.0, 0.0), 0.0), ((0.0, 2.0), 1.0), ((3.0, 1.0), 0.25)] {
        let mut v = tagged_forest(stand_project(0.5), &[("leaf_type", "needleleaved")]);
        let model = |leaf: Leaf| {
            let mut found = v.tags.iter().filter(|(_, t)| t.leaf == leaf);
            found.next().expect("a model").0.clone()
        };
        let models = [
            (model(Leaf::Broadleaved), weights.0),
            (model(Leaf::Needleleaved), weights.1),
            ("dz\\plants\\unknown.p3d".to_owned(), 5.0),
        ];
        v.p.fills = vec![FillSetting {
            id: "forest".to_owned(),
            form: FillForm::Tree,
            spacing_m: 3.0,
            density_per_ha: 300.0,
            max_slope_deg: 45.0,
            half_density_from_deg: 35.0,
            scale: (0.9, 1.1),
            tilt_deg: 0.0,
            models: models.into_iter().collect(),
        }];
        let input = floor_input(&v);
        let found = conifer_shares(&input)((500.0, 500.0));
        assert!((found - share).abs() < 1e-9, "{found} instead of {share}");
    }
}

/// A `[[fill]]` of `forest` may name a plant of the dwarf-pine belt, which the automatic choice does not know: it counts
/// as what it is. The species of a band never mean a marked model.
#[test]
fn the_conifer_share_knows_the_belt_plants_a_fill_names_only() {
    const FLAT: &str = "naves\\test\\flat.p3d";
    const FULL: &str = "naves\\test\\full.p3d";
    let mut v = tagged_forest(stand_project(0.5), &[("leaf_type", "broadleaved")])
        .with_belt_plants(FLAT, FULL);
    let broad = (v.tags.iter().find(|(_, t)| t.leaf == Leaf::Broadleaved))
        .expect("a model")
        .0
        .clone();
    v.p.fills = vec![FillSetting {
        id: "forest".to_owned(),
        form: FillForm::Tree,
        spacing_m: 3.0,
        density_per_ha: 300.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: [(broad, 1.0), (FLAT.to_owned(), 3.0)].into_iter().collect(),
    }];
    let found = conifer_shares(&floor_input(&v))((500.0, 500.0));
    assert!((found - 0.75).abs() < 1e-9, "{found}");

    // the only model of the band's species is a marked tree: the share is that of the band
    let mut v = one_band_forest(0.6, &[("testpine", 1.0)], &[]);
    let marked = TreeTags {
        species: "testpine".to_owned(),
        kind: ModelKind::Tree,
        ..mugo(3)
    };
    v.named_tags.insert(FLAT.to_owned(), marked);
    let found = conifer_shares(&floor_input(&v))((500.0, 500.0));
    assert!((found - 0.4).abs() < 1e-9, "{found}");
}
