// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Procedural terrain layers: satellite image, surface mask and tile material of every terrain tile.
//!
//! Geometry (tile size, overlap, texture-coordinate transform) follows Livonia, see
//! `docs/formats/terrain-layers.md`. Tiles are numbered from the north-west corner; the land grid and the
//! material index are south row first like the heightmap.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, RgbImage, RgbaImage};
use naves_core::climate::Climate;
use naves_core::heightmap::Heightmap;
use naves_core::imagery::{ImageryError, MapRect, TileImagery};
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use rayon::prelude::*;

use crate::blend::{BorderDistance, ClassMix, border_distance, class_mix, dithered, pixel_centre};
use crate::rvmat::tile_material;

/// Land cells per tile side, as on Livonia. The game client sizes its land segments from this (the
/// land cells that share one satellite texture); with bigger tiles it overflows a fixed 128-height buffer
/// and crashes.
const CELLS_PER_TILE: u32 = 8;
/// Image pixels per land cell (Livonia: 50 m cells, 0.83 m per pixel).
const PX_PER_CELL: f64 = 60.0;
/// Tile image side in pixels.
const TILE_PX: u32 = 512;
/// Overlap on every side of a tile image in pixels.
const OVERLAP_PX: u32 = 16;
/// Material slots of one terrain tile: the four colours its mask can select (black, red, green, blue).
const SLOTS: usize = 4;
/// The tile grid of a map.
#[derive(Debug, Clone, PartialEq)]
pub struct TileGrid {
    /// Tiles from west to east.
    pub tiles_x: u32,
    /// Tiles from north to south.
    pub tiles_y: u32,
    /// Image side in pixels.
    pub tile_px: u32,
    /// Overlap on every side in pixels.
    pub overlap_px: u32,
    /// Metres per image pixel.
    pub px_m: f64,
}

/// The tile grid for a square map of `map_size_m` metres with `land_size` × `land_size` land cells.
///
/// A tile is 8 × 8 land cells with 60 image pixels per cell, so `px_m = cell / 60`.
#[must_use]
pub fn tile_grid(map_size_m: f64, land_size: u32) -> TileGrid {
    let tiles = (land_size / CELLS_PER_TILE).max(1);
    let cell = map_size_m / f64::from(land_size.max(1));
    TileGrid {
        tiles_x: tiles,
        tiles_y: tiles,
        tile_px: TILE_PX,
        overlap_px: OVERLAP_PX,
        px_m: cell / PX_PER_CELL,
    }
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "texture coordinates and sizes are far inside the f32 range"
    )]
    let v = v as f32;
    v
}

impl TileGrid {
    /// Side of the area a tile covers, in metres (the image minus its overlap).
    fn tile_m(&self) -> f64 {
        f64::from(self.tile_px - 2 * self.overlap_px) * self.px_m
    }

    /// Texture-coordinate scale: image units per metre.
    #[must_use]
    pub fn aside(&self) -> f32 {
        narrow(1.0 / (f64::from(self.tile_px) * self.px_m))
    }

    /// The `pos` of the texture-coordinate transform of tile (`tx`, `ty`); `ty` counts from the north.
    #[must_use]
    pub fn uv_pos(&self, tx: u32, ty: u32) -> (f32, f32) {
        let overlap = narrow(f64::from(self.overlap_px) / f64::from(self.tile_px));
        let step = self.aside() * narrow(self.tile_m());
        let x = overlap - narrow(f64::from(tx)) * step;
        let y = overlap + narrow(f64::from(self.tiles_y.saturating_sub(ty))) * step;
        (x, y)
    }

    /// The integer global mask coordinate of image pixel (`px`, `py`) of tile (`tx`, `ty`): the column from the west
    /// and the row from the north, negative in the overlap west and north of the map. Both tiles that write a pixel of
    /// the overlap agree on it, which is what a soft ground edge measures from.
    fn global_px(&self, (tx, ty): (u32, u32), px: u32, py: u32) -> (i64, i64) {
        let step = i64::from(self.tile_px - 2 * self.overlap_px);
        let overlap = i64::from(self.overlap_px);
        (
            i64::from(tx) * step + i64::from(px) - overlap,
            i64::from(ty) * step + i64::from(py) - overlap,
        )
    }

    /// The map position of the centre of the global mask pixel (`gx`, `gy`) of a map `map_size_m` metres wide.
    fn pixel_pos(&self, map_size_m: f64, (gx, gy): (i64, i64)) -> (f64, f64) {
        (
            pixel_centre(gx, self.px_m),
            map_size_m - pixel_centre(gy, self.px_m),
        )
    }
}

/// A surface's terrain textures: the normal map and the colour map of a ground class. The class itself carries the
/// colour of the satellite image ([`SurfaceClass::rgb`]).
///
/// Every texture lives in one of the surface packs of the install, which a project needs at build time: `addon` is
/// the pack's `CfgPatches` class (a world lists it in `requiredAddons`) and `pbo` its archive, relative to the
/// install (`docs/formats/terrain-layers.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Material {
    /// Normal/height texture path (`_nopx`).
    pub nopx: &'static str,
    /// Colour texture path (`_ca`).
    pub ca: &'static str,
    /// The pack's `CfgPatches` class, as a world names it in `requiredAddons`.
    pub addon: &'static str,
    /// The pack's archive, relative to the DayZ install.
    pub pbo: &'static str,
}

/// The material of surface `name` of `pack`: `<pack>\data\terrain\<name>_nopx.paa` and `..._ca.paa`, from the
/// surface pack `addon` in `pbo`.
macro_rules! surface {
    ($pack:literal, $name:literal, $addon:literal, $pbo:literal) => {
        Material {
            nopx: concat!($pack, "\\data\\terrain\\", $name, "_nopx.paa"),
            ca: concat!($pack, "\\data\\terrain\\", $name, "_ca.paa"),
            addon: $addon,
            pbo: $pbo,
        }
    };
}

/// The material of a surface of the Livonia pack `surfaces_bliss`, which ships with the game.
macro_rules! bliss {
    ($name:literal) => {
        surface!(
            "dz\\surfaces_bliss",
            $name,
            "DZ_Surfaces_Bliss",
            "Addons/surfaces_bliss.pbo"
        )
    };
}

/// The material of a surface of the Sakhal DLC pack `surfaces_sakhal`.
macro_rules! sakhal {
    ($name:literal) => {
        surface!(
            "dz\\surfaces_sakhal",
            $name,
            "DZ_Surfaces_Sakhal",
            "sakhal/Addons/surfaces_sakhal.pbo"
        )
    };
}

/// The material of a surface of the Nasdara DLC pack `surfaces_nasdara`, whose PBO prefix is `surfaces_takistan`.
macro_rules! nasdara {
    ($name:literal) => {
        surface!(
            "dz\\surfaces_takistan",
            $name,
            "DZ_Surfaces_Nasdara",
            "nasdara/addons/surfaces_nasdara.pbo"
        )
    };
}

/// The material of every ground class: what a tile material names in the stage of a slot, and what the game draws
/// where the mask selects it.
///
/// There is one table per climate (design 5.1); [`Materials::of`] returns the one a project uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Materials {
    entries: [(SurfaceClass, Material); SurfaceClass::ALL.len()],
}

impl Materials {
    /// The temperate materials: the surfaces of the Livonia pack `surfaces_bliss`, except snow from the Sakhal pack
    /// and sand from the Nasdara one. A meadow, a scrub, an orchard and every other class that borrows a texture
    /// keeps its own class on the satellite image; flowers have no `_nopx` file of their own, so the meadow borrows
    /// the grass one (see `docs/formats/terrain-layers.md`).
    pub const TEMPERATE: Materials = Materials {
        entries: [
            (SurfaceClass::Grass, bliss!("en_grass1")),
            (SurfaceClass::Rock, bliss!("en_stones")),
            (SurfaceClass::ForestConifer, bliss!("en_forest_con")),
            (SurfaceClass::ForestDeciduous, bliss!("en_forest_dec")),
            (SurfaceClass::Soil, bliss!("en_soil")),
            // the game's `en_tarmac` has no texture files; Livonia uses the worn `en_tarmac_old`
            (SurfaceClass::Tarmac, bliss!("en_tarmac_old")),
            (
                SurfaceClass::Meadow,
                Material {
                    nopx: "dz\\surfaces_bliss\\data\\terrain\\en_grass1_nopx.paa",
                    ca: "dz\\surfaces_bliss\\data\\terrain\\en_flowers1_ca.paa",
                    addon: "DZ_Surfaces_Bliss",
                    pbo: "Addons/surfaces_bliss.pbo",
                },
            ),
            (SurfaceClass::Farmland, bliss!("en_stubble")),
            (SurfaceClass::Scrub, bliss!("en_grass1")),
            (SurfaceClass::Orchard, bliss!("en_grass1")),
            (SurfaceClass::Settlement, bliss!("en_soil")),
            (SurfaceClass::WaterBed, bliss!("en_soil")),
            (SurfaceClass::Snow, sakhal!("sakhal_snow")),
            (SurfaceClass::Sand, nasdara!("nasdara_sand")),
        ],
    };

    /// The cold materials: Sakhal's surfaces, which have a grass, a gravel and two forest floors of their own. The
    /// pack has no soil, so soil, farmland, the settlement and the water bed keep Livonia's `en_soil`, and tarmac
    /// stays `en_tarmac_old`.
    pub const COLD: Materials = Materials {
        entries: [
            (SurfaceClass::Grass, sakhal!("sakhal_grass_green")),
            (SurfaceClass::Rock, sakhal!("sakhal_gravel")),
            (SurfaceClass::ForestConifer, sakhal!("sakhal_forest_spruce")),
            (
                SurfaceClass::ForestDeciduous,
                sakhal!("sakhal_forest_birch"),
            ),
            (SurfaceClass::Soil, bliss!("en_soil")),
            (SurfaceClass::Tarmac, bliss!("en_tarmac_old")),
            (SurfaceClass::Meadow, sakhal!("sakhal_grass_brown")),
            (SurfaceClass::Farmland, bliss!("en_soil")),
            (SurfaceClass::Scrub, sakhal!("sakhal_grass_green")),
            (SurfaceClass::Orchard, sakhal!("sakhal_grass_green")),
            (SurfaceClass::Settlement, bliss!("en_soil")),
            (SurfaceClass::WaterBed, bliss!("en_soil")),
            (SurfaceClass::Snow, sakhal!("sakhal_snow")),
            (SurfaceClass::Sand, nasdara!("nasdara_sand")),
        ],
    };

    /// The dry materials: Nasdara's dry grass, stony ground and one pine forest floor. The pack has a soil, which
    /// soil, farmland, the settlement and the water bed take; a meadow is the same dry grass (the pack's flower
    /// surfaces have no `_nopx` file), and tarmac stays Livonia's `en_tarmac_old`.
    pub const DRY: Materials = Materials {
        entries: [
            (SurfaceClass::Grass, nasdara!("nasdara_grass_dry")),
            (SurfaceClass::Rock, nasdara!("nasdara_stony")),
            (SurfaceClass::ForestConifer, nasdara!("nasdara_forest_pine")),
            (
                SurfaceClass::ForestDeciduous,
                nasdara!("nasdara_forest_pine"),
            ),
            (SurfaceClass::Soil, nasdara!("nasdara_soil")),
            (SurfaceClass::Tarmac, bliss!("en_tarmac_old")),
            (SurfaceClass::Meadow, nasdara!("nasdara_grass_dry")),
            (SurfaceClass::Farmland, nasdara!("nasdara_soil")),
            (SurfaceClass::Scrub, nasdara!("nasdara_grass_dry")),
            (SurfaceClass::Orchard, nasdara!("nasdara_grass_dry")),
            (SurfaceClass::Settlement, nasdara!("nasdara_soil")),
            (SurfaceClass::WaterBed, nasdara!("nasdara_soil")),
            (SurfaceClass::Snow, sakhal!("sakhal_snow")),
            (SurfaceClass::Sand, nasdara!("nasdara_sand")),
        ],
    };

    /// The materials of `climate`.
    #[must_use]
    pub fn of(climate: Climate) -> &'static Materials {
        match climate {
            Climate::Temperate => &Materials::TEMPERATE,
            Climate::Cold => &Materials::COLD,
            Climate::Dry => &Materials::DRY,
        }
    }

    /// The material of `class`.
    #[must_use]
    pub fn get(&self, class: SurfaceClass) -> Option<&Material> {
        self.entries
            .iter()
            .find(|(entry, _)| *entry == class)
            .map(|(_, material)| material)
    }
}

/// The material `class` is drawn with when its own surface pack is missing: the (temperate) material of the class,
/// and for a class whose temperate material is in a missing pack as well the material of its nearest class from the
/// palette table ([`nearest`]: snow → rock, sand → soil), until a pack the install has is reached — the Livonia pack
/// holds a texture for every class. `None` only when no surface pack at all is installed.
fn fallback(class: SurfaceClass, temperate: &Materials, install: &Path) -> Option<Material> {
    let mut class = Some(class);
    for _ in 0..NEAREST_STEPS {
        let here = class?;
        if let Some(material) = temperate.get(here)
            && install.join(material.pbo).is_file()
        {
            return Some(*material);
        }
        class = nearest(here);
    }
    None
}

/// A surface pack that the install lacks, and the ground classes that lose their own texture because of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingPack {
    /// The pack's `CfgPatches` class.
    pub addon: &'static str,
    /// The pack's archive, relative to the DayZ install.
    pub pbo: &'static str,
    /// The classes that lose their own texture to this pack, in the order of [`SurfaceClass::ALL`].
    pub classes: Vec<SurfaceClass>,
}

impl Material {
    /// The name of the surface whose textures this material holds, taken from its colour map: `en_stones` for
    /// `...\en_stones_ca.paa`. What a warning or a report calls the material.
    #[must_use]
    pub fn surface(&self) -> &'static str {
        let name = self.ca.rsplit('\\').next().unwrap_or(self.ca);
        name.strip_suffix("_ca.paa").unwrap_or(name)
    }
}

/// The materials of a climate, and the packs of the install that it names but does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClimateMaterials {
    /// The material of every class: the climate's own, or for a class whose pack is missing the temperate one.
    pub materials: Materials,
    /// One entry per missing pack, in the order of the addon names.
    pub missing: Vec<MissingPack>,
}

impl ClimateMaterials {
    /// The `ground_material_missing` warnings, one per missing pack that the map uses: the pack, its archive, and for
    /// every class that lost its texture the surface it is drawn with instead.
    ///
    /// `used` is the classes the tile palettes of the map name ([`LayerSet::classes`]): a class that no tile draws
    /// is no reason to warn, so a temperate map without snow says nothing about the Sakhal pack, and a pack that no
    /// used class needs is not named at all.
    #[must_use]
    pub fn warnings(&self, used: &BTreeSet<SurfaceClass>) -> Vec<String> {
        self.missing
            .iter()
            .filter_map(|pack| {
                let classes: Vec<String> = pack
                    .classes
                    .iter()
                    .filter(|class| used.contains(class))
                    .map(|class| {
                        let surface = self
                            .materials
                            .get(*class)
                            .map_or("no texture", Material::surface);
                        format!("{} is drawn with {surface}", class.id())
                    })
                    .collect();
                if classes.is_empty() {
                    return None;
                }
                Some(format!(
                    "ground_material_missing: {} is not installed ({}): {}; install the game's DLC folder",
                    pack.addon,
                    pack.pbo,
                    classes.join(", ")
                ))
            })
            .collect()
    }
}

/// The materials of `climate` for a project whose DayZ install is `install` (the folder with `Addons/`), with every
/// class whose surface pack the install lacks falling back to the (temperate) material of the class, and for a class
/// whose temperate material is in a missing pack as well to the material of its nearest class (snow → rock,
/// sand → soil), which the Livonia pack holds.
///
/// A missing pack is reported so that the build can say so (`ground_material_missing`); a missing DLC folder (the
/// Sakhal or Nasdara surfaces) is the usual cause. Without an install (`None`, or a folder without `Addons/`)
/// nothing is checked and nothing falls back.
#[must_use]
pub fn climate_materials(climate: Climate, install: Option<&Path>) -> ClimateMaterials {
    let materials = *Materials::of(climate);
    let temperate = Materials::TEMPERATE;
    let install = install.filter(|dir| dir.join("Addons").is_dir());
    let Some(install) = install else {
        return ClimateMaterials {
            materials,
            missing: Vec::new(),
        };
    };
    let mut missing: BTreeMap<(&'static str, &'static str), Vec<SurfaceClass>> = BTreeMap::new();
    let mut entries = materials.entries;
    for (class, material) in &mut entries {
        if install.join(material.pbo).is_file() {
            continue;
        }
        missing
            .entry((material.addon, material.pbo))
            .or_default()
            .push(*class);
        if let Some(replacement) = fallback(*class, &temperate, install) {
            *material = replacement;
        }
    }
    ClimateMaterials {
        materials: Materials { entries },
        missing: missing
            .into_iter()
            .map(|((addon, pbo), classes)| MissingPack {
                addon,
                pbo,
                classes,
            })
            .collect(),
    }
}

/// The warning for an install that lacks the world pack of the climate (`world_pack_missing`): the cold and the dry
/// climate inherit a world class of the Sakhal or the Nasdara DLC folder, and a client without that pack does not know
/// the class, so the world does not load at all.
///
/// `None` when the climate needs no pack of its own (temperate: `Enoch` ships with the game), when the pack is there,
/// and for a folder without `Addons/`, which is no DayZ install and is not checked. The pack is looked for the way
/// [`climate_materials`] looks for a surface pack, by its archive in the install.
#[must_use]
pub fn missing_world_pack(climate: Climate, install: &Path) -> Option<String> {
    let pack = climate.world_pack()?;
    if !install.join("Addons").is_dir() || install.join(pack).is_file() {
        return None;
    }
    Some(format!(
        "world_pack_missing: the {} climate inherits the world class {} from the {} pack ({pack}), which this \
         install does not have: the client will fail to load the world",
        climate.id(),
        climate.world_class(),
        climate.world_addon()
    ))
}

/// The four materials of one tile: what the black, red, green and blue pixels of its mask select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// The class of every slot; `None` for a slot that a tile with fewer than four classes leaves empty.
    pub slots: [Option<SurfaceClass>; SLOTS],
    /// The class a class without a slot ends up in when the nearest table leads nowhere: the class of the palette with
    /// the most pixels on the tile (ties: the first in [`SurfaceClass::ALL`]), which is not slot 0 any more now that
    /// edited classes take the first slots. With four edited classes the dominant background may have lost its slot;
    /// it then goes to the most frequent of the edited classes. `None` for a palette without any class.
    pub fallback: Option<SurfaceClass>,
}

impl Palette {
    /// The slot `class` is drawn in, if this palette has one for it.
    fn slot_of(self, class: SurfaceClass) -> Option<usize> {
        self.slots.iter().position(|slot| *slot == Some(class))
    }

    /// The class of the palette that `class` is drawn with: [`nearest`] and then the table again until a class of
    /// the palette is reached, the palette's [`fallback`](Self::fallback) as the last resort. `None` only for a palette without any class.
    fn merge(self, class: SurfaceClass) -> Option<SurfaceClass> {
        let mut class = class;
        for _ in 0..NEAREST_STEPS {
            if self.slot_of(class).is_some() {
                return Some(class);
            }
            match nearest(class) {
                Some(next) => class = next,
                None => break,
            }
        }
        self.fallback
    }
}

/// The class a ground class without a slot of its own is drawn with (design 5.2): the fixed nearest table. `None`
/// for the three classes that are nearest to nothing, which go to slot 0.
fn nearest(class: SurfaceClass) -> Option<SurfaceClass> {
    match class {
        SurfaceClass::Meadow | SurfaceClass::Orchard | SurfaceClass::Scrub => {
            Some(SurfaceClass::Grass)
        }
        SurfaceClass::Farmland
        | SurfaceClass::Settlement
        | SurfaceClass::WaterBed
        | SurfaceClass::Tarmac
        | SurfaceClass::Sand => Some(SurfaceClass::Soil),
        SurfaceClass::Snow => Some(SurfaceClass::Rock),
        // the two forest floors point at each other
        SurfaceClass::ForestConifer => Some(SurfaceClass::ForestDeciduous),
        SurfaceClass::ForestDeciduous => Some(SurfaceClass::ForestConifer),
        SurfaceClass::Grass | SurfaceClass::Rock | SurfaceClass::Soil => None,
    }
}

/// How many steps of [`nearest`] a class follows before it goes to slot 0: more than any row of the table needs, and
/// so also the end of the circle the two forest floors walk.
const NEAREST_STEPS: usize = 4;

/// The palette of one tile and the classes its slots have no room for.
///
/// A class that ground edits painted on at least `min_edited` of its pixels (`edited`; no class qualifies with 0 or
/// with no entry) is a priority class: the priority classes take the slots first, the one with the most edited pixels
/// first, then the one with the most pixels. The other classes follow by pixel count. Slot 0 is the first of them; of
/// equal counts the class that comes first in [`SurfaceClass::ALL`] wins, so a build is the same every time.
/// Every class without a slot comes back in the second map, mapped to the class of the palette it is drawn with
/// (the fixed nearest table, followed until a class of the palette is reached); its pixels take that class's slot.
#[must_use]
pub fn tile_palette(
    counts: &BTreeMap<SurfaceClass, u32>,
    edited: &BTreeMap<SurfaceClass, u32>,
    min_edited: u32,
) -> (Palette, BTreeMap<SurfaceClass, SurfaceClass>) {
    let edited_of = |class: &SurfaceClass| edited.get(class).copied().unwrap_or(0);
    let priority = |class: &SurfaceClass| {
        let n = edited_of(class);
        n > 0 && n >= min_edited
    };
    // a `BTreeMap` is in the order of the classes, so a stable sort keeps the ties in that order
    let mut ranked: Vec<(SurfaceClass, u32)> = counts
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(class, count)| (*class, *count))
        .collect();
    ranked.sort_by_key(|(class, count)| {
        if priority(class) {
            (0_u8, Reverse(edited_of(class)), Reverse(*count))
        } else {
            (1_u8, Reverse(0), Reverse(*count))
        }
    });
    let mut slots = [None; SLOTS];
    for (slot, (class, _)) in slots.iter_mut().zip(&ranked) {
        *slot = Some(*class);
    }
    // the most frequent class of the palette, of equal counts the first in the class order
    let fallback = ranked
        .iter()
        .take(SLOTS)
        .min_by_key(|(class, count)| (Reverse(*count), *class))
        .map(|(class, _)| *class);
    let palette = Palette { slots, fallback };
    let mut merged = BTreeMap::new();
    for (class, _) in ranked.iter().skip(SLOTS) {
        if let Some(target) = palette.merge(*class) {
            merged.insert(*class, target);
        }
    }
    (palette, merged)
}

/// The slot of every class on one tile: the palette's own classes, and for a class the palette has no room for the
/// slot of the class it is merged into.
struct TileSlots {
    palette: Palette,
    merged: BTreeMap<SurfaceClass, SurfaceClass>,
}

impl TileSlots {
    /// The slot `class` is drawn in; a class that no rule reached falls back to slot 0.
    fn slot(&self, class: SurfaceClass) -> usize {
        self.palette
            .slot_of(class)
            .or_else(|| {
                self.merged
                    .get(&class)
                    .and_then(|target| self.palette.slot_of(*target))
            })
            .or_else(|| {
                // a class from beyond the tile (a band pixel at its edge): the slot of the class it merges into
                self.palette
                    .merge(class)
                    .and_then(|target| self.palette.slot_of(target))
            })
            .unwrap_or(0)
    }
}

/// The mask colour of a layer slot: black, red, green and blue at full alpha are slots 0 to 3. A tile has no fifth
/// slot: the game reads the layer of a pixel from its colour and ignores its alpha (`docs/formats/terrain-layers.md`).
fn mask_rgba(slot: usize) -> [u8; 4] {
    match slot {
        1 => [255, 0, 0, 255],
        2 => [0, 255, 0, 255],
        3 => [0, 0, 255, 255],
        _ => [0, 0, 0, 255],
    }
}

/// Everything the terrain layers produce.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerSet {
    /// In-game paths of the tile materials; entry 0 is the empty string (no material), as in the 8WVR.
    pub materials: Vec<String>,
    /// `land_size * land_size` indices into `materials`, south row first.
    pub material_index: Vec<u16>,
    /// Files relative to the world folder, with `/` separators: PNG images and tile materials.
    pub files: Vec<(String, Vec<u8>)>,
    /// The surface packs (`CfgPatches` classes) whose material a tile of the map names: what the world's
    /// `requiredAddons` needs next to its own.
    pub addons: BTreeSet<&'static str>,
    /// The ground classes a tile palette of the map names, in the order of [`SurfaceClass::ALL`]: the classes that
    /// the map draws at all. What a `ground_material_missing` warning is filtered by.
    pub classes: BTreeSet<SurfaceClass>,
    /// Mask pixels per ground class that a tile draws with the slot of another class, summed over the whole map:
    /// what the `ground_class_merged` report reads.
    pub merged: BTreeMap<SurfaceClass, u64>,
    /// The tiles where a class that ground edits painted had no slot and is drawn as the nearest class, with those
    /// classes: what the `ground_edit_merged` warning and report entry read.
    pub edit_merged: Vec<((u32, u32), Vec<SurfaceClass>)>,
    /// Mask pixels the map writes, the overlaps of the tiles included: the whole that `merged` counts a share of.
    pub pixels: u64,
    /// Share of the map that the imagery covers (0 without imagery).
    pub imagery_share: f64,
}

fn encode_png(img: &image::DynamicImage) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    // Writing into memory cannot fail; a failure would leave the buffer empty and fail the layer tests.
    img.write_to(&mut buf, ImageFormat::Png).ok();
    buf.into_inner()
}

struct TileImages {
    satellite: Vec<u8>,
    mask: Vec<u8>,
    /// Pixels inside the map that the imagery covers, and pixels inside the map.
    covered: u64,
    inside: u64,
}

/// The satellite colour of a pixel: the imagery colour times the brightness, rounded and clamped.
fn bright(rgb: [u8; 3], brightness: f64) -> [u8; 3] {
    rgb.map(|c| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the product is rounded and clamped to 0..=255"
        )]
        let v = (f64::from(c) * brightness).round().clamp(0.0, 255.0) as u8;
        v
    })
}

/// The ground of a map and its border distances: what a mask pixel's class mix reads.
struct Ground<'a> {
    surfaces: &'a SurfaceGrid,
    border: &'a BorderDistance,
}

/// The colour of a pixel without imagery: the colour of its class, or the mean of the class colours of a band pixel
/// weighted by their shares.
fn mix_rgb(mix: &ClassMix) -> [u8; 3] {
    match mix {
        ClassMix::One(class) => class.rgb(),
        ClassMix::Mixed(weights) => {
            let mut sum = [0.0_f64; 3];
            for (class, weight) in SurfaceClass::ALL.iter().zip(weights) {
                for (total, c) in sum.iter_mut().zip(class.rgb()) {
                    *total += weight * f64::from(c);
                }
            }
            sum.map(|v| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "the mean of colours is rounded and clamped to 0..=255"
                )]
                let v = v.round().clamp(0.0, 255.0) as u8;
                v
            })
        }
    }
}

/// The satellite image and the mask of one tile: the tile's palette decides the slot of every mask pixel, its ground
/// class the colour of the pixel on the satellite image.
fn render_tile(
    hm: &Heightmap,
    grid: &TileGrid,
    map_size_m: f64,
    (tx, ty): (u32, u32),
    ground: &Ground<'_>,
    slots: &TileSlots,
    imagery: Option<&TileImagery<'_>>,
) -> Result<TileImages, ImageryError> {
    let size = grid.tile_px;
    let mut sat = RgbImage::new(size, size);
    let mut mask = RgbaImage::new(size, size);
    let tile_m = grid.tile_m();
    let west = f64::from(tx) * tile_m;
    let north = map_size_m - f64::from(ty) * tile_m;
    let overlap = f64::from(grid.overlap_px);
    // the pixel centres of the tile, with its overlap, as one rectangle of the map
    let painted = imagery
        .map(|i| {
            i.composite.paint(
                i.project,
                &MapRect {
                    west: west - overlap * grid.px_m,
                    north: north + overlap * grid.px_m,
                    step_x: grid.px_m,
                    step_y: grid.px_m,
                    width: size,
                    height: size,
                },
            )
        })
        .transpose()?;
    let brightness = imagery.map_or(1.0, |i| i.project.imagery.brightness);
    let (mut covered, mut inside) = (0_u64, 0_u64);
    for py in 0..size {
        for px in 0..size {
            let (gx, gy) = grid.global_px((tx, ty), px, py);
            let (x, y) = grid.pixel_pos(map_size_m, (gx, gy));
            let here = hm.sample(x, y);
            let mix = class_mix(
                ground.surfaces,
                ground.border,
                gx,
                gy,
                grid.px_m,
                map_size_m,
            );
            let class = dithered(&mix, gx, gy);
            let seen = painted.as_ref().and_then(|pixels| {
                let at = usize::try_from(py * size + px).ok()?;
                pixels.get(at).copied().flatten()
            });
            if (0.0..=map_size_m).contains(&x) && (0.0..=map_size_m).contains(&y) {
                inside += 1;
                covered += u64::from(seen.is_some());
            }
            mask.put_pixel(px, py, image::Rgba(mask_rgba(slots.slot(class))));
            if let Some(colour) = seen {
                // the image holds its own shadows: no baked shading
                sat.put_pixel(px, py, image::Rgb(bright(colour, brightness)));
                continue;
            }
            // Light baked shading: the game lights the terrain itself, and deeper shadows made rock faces
            // nearly black.
            let shade = 0.7 + 0.3 * here.hillshade();
            let lit = |c: u8| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "the product is rounded and within 0..=255"
                )]
                let v = (f32::from(c) * shade).round().clamp(0.0, 255.0) as u8;
                v
            };
            sat.put_pixel(px, py, image::Rgb(mix_rgb(&mix).map(lit)));
        }
    }
    Ok(TileImages {
        satellite: encode_png(&image::DynamicImage::ImageRgb8(sat)),
        mask: encode_png(&image::DynamicImage::ImageRgba8(mask)),
        covered,
        inside,
    })
}

/// The mask pixels of a tile per ground class, the overlap included: every pixel the mask writes has a slot. The
/// second map counts the pixels whose cell a ground edit painted, by the class of that cell, and the number is that of the
/// rock under water ([`SurfaceGrid::is_under_water`]).
fn tile_counts(
    grid: &TileGrid,
    map_size_m: f64,
    (tx, ty): (u32, u32),
    surfaces: &SurfaceGrid,
) -> (
    BTreeMap<SurfaceClass, u32>,
    BTreeMap<SurfaceClass, u32>,
    u32,
) {
    let mut under_water = 0;
    let mut counts: BTreeMap<SurfaceClass, u32> = BTreeMap::new();
    let mut edited: BTreeMap<SurfaceClass, u32> = BTreeMap::new();
    for py in 0..grid.tile_px {
        for px in 0..grid.tile_px {
            let (x, y) = grid.pixel_pos(map_size_m, grid.global_px((tx, ty), px, py));
            let (col, row) = surfaces.cell_at(x, y);
            let index = surfaces.cell_index(col, row);
            let class = index
                .and_then(|index| surfaces.class_of(index))
                .unwrap_or(SurfaceClass::Grass);
            *counts.entry(class).or_insert(0) += 1;
            if index.is_some_and(|index| surfaces.is_edited(index)) {
                *edited.entry(class).or_insert(0) += 1;
            }
            if class == SurfaceClass::Rock
                && index.is_some_and(|index| surfaces.is_under_water(index))
            {
                under_water += 1;
            }
        }
    }
    (counts, edited, under_water)
}

/// The fewest edited pixels that give a class a slot: 16 square metres of them, rounded up.
fn min_edited_pixels(grid: &TileGrid) -> u32 {
    let area = grid.px_m * grid.px_m;
    let most = grid.tile_px.saturating_mul(grid.tile_px);
    (1..=most)
        .find(|n| f64::from(*n) * area >= 16.0)
        .unwrap_or(most)
}

/// The palette of one tile, how many of its pixels each merged class costs, and the classes among the merged ones
/// that ground edits painted.
fn tile_slots(
    grid: &TileGrid,
    map_size_m: f64,
    tile: (u32, u32),
    surfaces: &SurfaceGrid,
) -> (TileSlots, BTreeMap<SurfaceClass, u64>, Vec<SurfaceClass>) {
    let (counts, edited, under_water) = tile_counts(grid, map_size_m, tile, surfaces);
    let fewest = min_edited_pixels(grid);
    // the rock under the water has to show, or the plants of the class it is merged into stand in the water; it comes
    // after what the user painted
    let mut first = edited.clone();
    if under_water >= fewest {
        first
            .entry(SurfaceClass::Rock)
            .and_modify(|n| *n = fewest.max(*n))
            .or_insert(fewest);
    }
    let (palette, merged) = tile_palette(&counts, &first, fewest);
    let pixels = merged
        .keys()
        .map(|class| (*class, u64::from(counts.get(class).copied().unwrap_or(0))))
        .collect();
    let edit_merged = merged
        .keys()
        .filter(|class| edited.get(class).is_some_and(|n| *n > 0))
        .copied()
        .collect();
    (TileSlots { palette, merged }, pixels, edit_merged)
}

/// Builds satellite images, masks and tile materials for the whole map.
///
/// `land_size` is the material grid size (a multiple of 8); `prefix` is the world's in-game path, for
/// example `naves\worlds\berchtesgaden`; `surfaces` decides the ground of every position and `materials` the
/// textures every ground class gets (the table of the world's climate). Where `imagery`
/// covers a pixel, the satellite image shows it (times the project's brightness, without baked shading);
/// everywhere else the class colour with its shading.
///
/// Every tile first counts the ground classes of its mask and takes its own four of them ([`tile_palette`]); the
/// classes that do not fit are drawn with the slot of the class they are merged into.
///
/// # Errors
///
/// [`ImageryError`] if a position of the map cannot be converted.
pub fn build_layers(
    hm: &Heightmap,
    land_size: u32,
    prefix: &str,
    surfaces: &SurfaceGrid,
    materials: &Materials,
    imagery: Option<&TileImagery<'_>>,
) -> Result<LayerSet, ImageryError> {
    let map_size_m = f64::from(hm.size) * f64::from(hm.cell_m);
    let grid = tile_grid(map_size_m, land_size);
    let coords: Vec<(u32, u32)> = (0..grid.tiles_y)
        .flat_map(|ty| (0..grid.tiles_x).map(move |tx| (tx, ty)))
        .collect();
    let border = border_distance(surfaces);
    let ground = Ground {
        surfaces,
        border: &border,
    };
    // A tile's mask cannot be drawn before its palette is known, so the classes of every tile are counted first.
    let palettes: Vec<(TileSlots, BTreeMap<SurfaceClass, u64>, Vec<SurfaceClass>)> = coords
        .par_iter()
        .map(|&tile| tile_slots(&grid, map_size_m, tile, surfaces))
        .collect();
    let merged = palettes
        .iter()
        .fold(BTreeMap::new(), |mut all, (_, pixels, _)| {
            for (class, count) in pixels {
                *all.entry(*class).or_insert(0) += count;
            }
            all
        });
    let pixels = u64::try_from(coords.len())
        .unwrap_or(0)
        .saturating_mul(u64::from(grid.tile_px))
        .saturating_mul(u64::from(grid.tile_px));
    let rendered: Vec<TileImages> = coords
        .par_iter()
        .zip(palettes.par_iter())
        .map(|(&tile, (slots, _, _))| {
            render_tile(hm, &grid, map_size_m, tile, &ground, slots, imagery)
        })
        .collect::<Result<_, _>>()?;
    let (covered, inside) = rendered
        .iter()
        .fold((0_u64, 0_u64), |(c, i), t| (c + t.covered, i + t.inside));

    let mut rvmats = vec![String::new()];
    let mut files = Vec::with_capacity(coords.len() * 3);
    let mut addons = BTreeSet::new();
    let mut classes = BTreeSet::new();
    let mut edit_merged = Vec::new();
    for ((&(tx, ty), images), (slots, _, edit)) in coords.iter().zip(rendered).zip(&palettes) {
        if !edit.is_empty() {
            edit_merged.push(((tx, ty), edit.clone()));
        }
        rvmats.push(format!("{prefix}\\data\\layers\\p_{tx:03}-{ty:03}.rvmat"));
        files.push((
            format!("data/layers/s_{tx:03}_{ty:03}_lco.png"),
            images.satellite,
        ));
        files.push((
            format!("data/layers/m_{tx:03}_{ty:03}_lca.png"),
            images.mask,
        ));
        for class in slots.palette.slots.iter().flatten() {
            classes.insert(*class);
            if let Some(material) = materials.get(*class) {
                addons.insert(material.addon);
            }
        }
        files.push((
            format!("data/layers/p_{tx:03}-{ty:03}.rvmat"),
            tile_material(&grid, tx, ty, prefix, &slots.palette, materials).into_bytes(),
        ));
    }

    let land = usize::try_from(land_size).unwrap_or(0);
    let cells = usize::try_from(CELLS_PER_TILE).unwrap_or(8);
    let tiles_x = usize::try_from(grid.tiles_x).unwrap_or(1);
    let tiles_y = usize::try_from(grid.tiles_y).unwrap_or(1);
    let mut material_index = Vec::with_capacity(land * land);
    for row in 0..land {
        let tile_row = (tiles_y - 1).saturating_sub(row / cells).min(tiles_y - 1);
        for col in 0..land {
            let tile_col = (col / cells).min(tiles_x - 1);
            let index = 1 + tile_row * tiles_x + tile_col;
            material_index.push(u16::try_from(index).unwrap_or(0));
        }
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "pixel counts are far below 2^52"
    )]
    let imagery_share = if inside == 0 {
        0.0
    } else {
        covered as f64 / inside as f64
    };
    Ok(LayerSet {
        materials: rvmats,
        material_index,
        files,
        addons,
        classes,
        merged,
        edit_merged,
        pixels,
        imagery_share,
    })
}
