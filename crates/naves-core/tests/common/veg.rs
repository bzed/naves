// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The synthetic map that the vegetation tests share: a project of 1000 map metres on flat ground.

#![allow(dead_code, reason = "each test file uses some of the helpers")]

use std::collections::BTreeMap;

use naves_core::climate::Climate;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::landcover::LandCover;
use naves_core::objects::GeneratedObject;
use naves_core::osm::land_from;
use naves_core::project::Project;
use naves_core::surface::{SurfaceGrid, SurfaceSources, build_surfaces, osm_ground_polygons};
use naves_core::surround::{Earthwork, ExclusionMask, Followers, Surroundings};
use naves_core::vegetation::bands::{Band, project_bands, with_tree_line};
use naves_core::vegetation::belt::{BeltPlants, split_belt};
use naves_core::vegetation::fills::{VegetationInput, place_fills, stand_bands, vegetation_fills};
use naves_core::vegetation::forest::{Forest, forest};
use naves_core::vegetation::measured::MeasuredCover;
use naves_core::vegetation::mountain::MountainGround;
use naves_core::vegetation::tags::{Kind, Leaf, SHIPPED_TAGS, Stand, TreeTags, read_tags};
use naves_core::vegetation::tree_line::TreeLineFrom;
use naves_formats::osm::OsmData;

pub const LAT: f64 = 47.585;

pub const LON: f64 = 12.965;

/// 2000 m real at half scale: a 1000 m map, 1024 surface cells of about 0.98 m.
pub fn project() -> Project {
    let mut p = Project::new("t", LAT, LON, 2000.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.scale.height = 1.0;
    // the tests of other things count plants: the density does not vary there (design 9.8; the tests at the end set it)
    p.vegetation.density_variation = 0.0;
    p
}

/// `WorldCover` that says `code(x, y)` for the map position of every pixel.
pub fn cover(p: &Project, code: impl Fn(f64, f64) -> u8) -> LandCover {
    cover_px(p, 0.0001, code)
}

/// [`cover`] with pixels of `pixel_deg` degrees.
pub fn cover_px(p: &Project, pixel_deg: f64, code: impl Fn(f64, f64) -> u8) -> LandCover {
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

pub fn flat_sized(size_m: f64) -> Heightmap {
    Heightmap {
        size: 256,
        cell_m: (size_m / 256.0) as f32,
        h: vec![100.0; 256 * 256],
    }
}

pub struct Veg {
    pub p: Project,
    pub osm: OsmData,
    pub frame: MapGeo,
    pub forest: Forest,
    pub surfaces: SurfaceGrid,
    pub surr: Surroundings,
    pub mask: ExclusionMask,
    pub followers: Followers,
    pub earth: Earthwork,
    pub hm: Heightmap,
    pub bands: Vec<Band>,
    pub stand_bands: Vec<bool>,
    /// The tags of the automatic choice.
    pub tags: BTreeMap<String, TreeTags>,
    /// All tags, the marked models included.
    pub named_tags: BTreeMap<String, TreeTags>,
    pub belt_plants: Option<BeltPlants>,
    pub crowns: BTreeMap<String, f64>,
    pub measured: Option<MeasuredCover>,
    pub mountain: Option<MountainGround>,
}

/// The made-up crown radii of the tests (no game data): spruce and pine 4 m, beech 7 m, oak 10 m, every other
/// species 5 m, a model of size class 1 half of that; the belt's own *Pinus mugo* has 1.5 and 1.75 m.
pub fn test_crowns(tags: &BTreeMap<String, TreeTags>) -> BTreeMap<String, f64> {
    tags.iter()
        .map(|(model, t)| {
            let full = if t.species == "pinusmugo" {
                // (our own models: 1.5 m flat, 1.75 m full-grown)
                return (model.clone(), if t.size == 1 { 1.5 } else { 1.75 });
            } else if t.species.starts_with("picea") || t.species.starts_with("pinus") {
                4.0
            } else if t.species.starts_with("fagus") {
                7.0
            } else if t.species.starts_with("quercus") {
                10.0
            } else {
                5.0
            };
            (model.clone(), if t.size == 1 { full / 2.0 } else { full })
        })
        .collect()
}

/// The tags of a plant of the belt of the size class `size`.
pub fn mugo(size: u8) -> TreeTags {
    TreeTags {
        species: "pinusmugo".to_owned(),
        leaf: Leaf::Needleleaved,
        kind: Kind::Bush,
        size,
        stand: Stand::Solitary,
        climate: vec![Climate::Temperate],
        variant: None,
        hedge: false,
        fruit: false,
        riparian: false,
        belt: true,
    }
}

impl Veg {
    pub fn new(
        p: Project,
        code: Option<&dyn Fn(f64, f64) -> u8>,
        osm: OsmData,
        surr: Surroundings,
        hm: Heightmap,
    ) -> Veg {
        let base = hm.clone();
        Veg::with_base(p, code, osm, surr, hm, &base)
    }

    pub fn with_base(
        p: Project,
        code: Option<&dyn Fn(f64, f64) -> u8>,
        osm: OsmData,
        surr: Surroundings,
        hm: Heightmap,
        base: &Heightmap,
    ) -> Veg {
        let frame = MapGeo::new(&p).unwrap();
        let land = land_from(&osm, frame.window(0.0).unwrap());
        let ground = osm_ground_polygons(&land, p.climate);
        let cover = code.map(|c| cover(&p, c));
        let sources = SurfaceSources {
            land_cover: cover.as_ref(),
            osm: Some(&land),
            osm_ground: &ground,
        };
        let surfaces = build_surfaces(&p, &hm, &sources).unwrap().grid;
        let forest = forest(&p, &hm, &sources, &surfaces, &[]).unwrap();
        let mask = ExclusionMask::new(&surr, frame.map_size_m());
        let followers = Followers::new(&surr);
        let earth = Earthwork::new(base, &hm);
        let bands = project_bands(&p);
        let named_tags = read_tags(SHIPPED_TAGS).unwrap();
        let crowns = test_crowns(&named_tags);
        let (tags, belt_plants) = split_belt(&named_tags, &crowns, p.climate);
        let stand_bands = stand_bands(&p, &bands, &tags);
        Veg {
            p,
            osm,
            frame,
            forest,
            surfaces,
            surr,
            mask,
            followers,
            earth,
            hm,
            bands,
            stand_bands,
            tags,
            named_tags,
            belt_plants,
            crowns,
            measured: None,
            mountain: None,
        }
    }

    /// A map with the tree line `line_m`, as the build has it: the bands moved to it, the drawn ground known.
    pub fn on_mountain(
        p: Project,
        code: &dyn Fn(f64, f64) -> u8,
        osm: OsmData,
        hm: Heightmap,
        (line_m, from): (f64, TreeLineFrom),
    ) -> Veg {
        let mut v = Veg::new(p, Some(code), osm, Surroundings::default(), hm);
        if from != TreeLineFrom::Profile {
            v.bands = with_tree_line(&v.bands, line_m);
        }
        v.stand_bands = stand_bands(&v.p, &v.bands, &v.tags);
        let land = land_from(&v.osm, v.frame.window(0.0).unwrap());
        let ground = osm_ground_polygons(&land, v.p.climate);
        let cover = cover(&v.p, code);
        let sources = SurfaceSources {
            land_cover: Some(&cover),
            osm: Some(&land),
            osm_ground: &ground,
        };
        let line = Some((line_m, from));
        v.mountain =
            MountainGround::new(&v.p, &v.hm, &sources, &v.surfaces, &v.bands, line).unwrap();
        v
    }

    /// The belt with plants of its own: `flat` and `full` are marked bushes of *Pinus mugo* with crowns of 1.5 and
    /// 1.75 m.
    pub fn with_belt_plants(mut self, flat: &str, full: &str) -> Veg {
        for (model, size) in [(flat, 1), (full, 2)] {
            self.named_tags.insert(model.to_owned(), mugo(size));
        }
        self.crowns = test_crowns(&self.named_tags);
        (self.tags, self.belt_plants) = split_belt(&self.named_tags, &self.crowns, self.p.climate);
        assert!(self.belt_plants.is_some());
        self
    }

    /// The belt as it was before it had plants of its own, for the tests of the game's plants there.
    pub fn without_belt_plants(mut self) -> Veg {
        self.belt_plants = None;
        self
    }

    pub fn input(&self) -> VegetationInput<'_> {
        VegetationInput {
            project: &self.p,
            osm: Some(&self.osm),
            frame: &self.frame,
            forest: &self.forest,
            surfaces: &self.surfaces,
            surroundings: &self.surr,
            mask: &self.mask,
            followers: &self.followers,
            earth: &self.earth,
            heightmap: &self.hm,
            bands: &self.bands,
            stand_bands: &self.stand_bands,
            tags: &self.tags,
            named_tags: &self.named_tags,
            belt_plants: self.belt_plants.as_ref(),
            crowns: &self.crowns,
            measured: self.measured.as_ref(),
            mountain: self.mountain.as_ref(),
            stop: naves_core::stop::Stop::NEVER,
        }
    }

    /// The objects of the tiles that the box touches.
    pub fn run(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<GeneratedObject> {
        let input = self.input();
        let fills = vegetation_fills(&input);
        let t = |v: f64| (v / 256.0).floor() as i32;
        let tiles: Vec<(i32, i32)> = (t(x0)..=t(x1))
            .flat_map(|x| (t(y0)..=t(y1)).map(move |y| (x, y)))
            .collect();
        place_fills(&input, &fills, Some(&tiles))
    }

    pub fn tag(&self, o: &GeneratedObject) -> &TreeTags {
        self.named_tags
            .get(&o.model)
            .unwrap_or_else(|| panic!("{} has no tags", o.model))
    }
}

pub fn plain(p: Project, code: Option<&dyn Fn(f64, f64) -> u8>) -> Veg {
    let osm = OsmData::default();
    let hm = flat_sized(1000.0);
    Veg::new(p, code, osm, Surroundings::default(), hm)
}

/// The crown radius of a placed tree (the made-up radii of [`test_crowns`] times its scale).
pub fn crown_of(v: &Veg, o: &GeneratedObject) -> f64 {
    v.crowns[&o.model] * o.scale
}

/// The share of the square from `from` of `side` m that the crowns of `trees` cover (1 m grid, overlaps once).
pub fn covered_ground(v: &Veg, trees: &[&GeneratedObject], from: f64, side: f64) -> f64 {
    covered_rect(v, trees, (from, from), (side, side))
}

/// [`covered_ground`] of the rectangle with the south-west corner `from` and the sides `side`.
pub fn covered_rect(
    v: &Veg,
    trees: &[&GeneratedObject],
    from: (f64, f64),
    side: (f64, f64),
) -> f64 {
    let (w, h) = (side.0 as usize, side.1 as usize);
    let mut hit = vec![false; w * h];
    for o in trees {
        let r = crown_of(v, o);
        let (x0, x1) = (
            (o.x - r - from.0).floor().max(0.0),
            (o.x + r - from.0).ceil(),
        );
        let (y0, y1) = (
            (o.y - r - from.1).floor().max(0.0),
            (o.y + r - from.1).ceil(),
        );
        for gy in y0 as usize..(y1.max(0.0) as usize).min(h) {
            for gx in x0 as usize..(x1.max(0.0) as usize).min(w) {
                let (cx, cy) = (from.0 + gx as f64 + 0.5, from.1 + gy as f64 + 0.5);
                if (cx - o.x).hypot(cy - o.y) <= r {
                    hit[gy * w + gx] = true;
                }
            }
        }
    }
    hit.iter().filter(|h| **h).count() as f64 / (w * h) as f64
}
