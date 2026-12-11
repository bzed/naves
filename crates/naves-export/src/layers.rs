// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Procedural terrain layers: satellite image, surface mask and tile material of every terrain tile.
//!
//! Geometry (tile size, overlap, texture-coordinate transform) follows Livonia, see
//! `docs/formats/terrain-layers.md`. Tiles are numbered from the north-west corner; the land grid and the
//! material index are south row first like the heightmap.

use std::io::Cursor;

use image::{ImageFormat, RgbImage, RgbaImage};
use naves_core::heightmap::Heightmap;
use naves_core::imagery::{ImageryError, MapRect, TileImagery};
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use rayon::prelude::*;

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
}

/// A surface layer: vanilla terrain textures and the colour it has on the satellite image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surface {
    /// Short name.
    pub name: &'static str,
    /// Normal/height texture path (`_nopx`).
    pub nopx: &'static str,
    /// Colour texture path (`_ca`).
    pub ca: &'static str,
    /// Colour on the satellite image.
    pub sat_rgb: [u8; 3],
}

/// The surfaces, indexed by [`naves_core::surface::SurfaceClass::slot`]: slot 0 is grass (black in the mask),
/// 1 rock (red), 2 the conifer floor (green), 3 soil (blue), 4 tarmac (alpha 128). A class without a slot of its own
/// is drawn with the surface of its nearest one (`SurfaceClass::slot`): a meadow with grass, snow with rock, a
/// deciduous floor with the conifer floor, sand and farmland with soil. Tarmac is `en_tarmacold` of the Livonia
/// surface pack, whose files are `en_tarmac_old_*` (the game's `en_tarmac` has no texture files); a tile material
/// lists it only where the tile's mask uses slot 4.
pub const SURFACES: &[Surface] = &[
    Surface {
        name: "grass",
        nopx: "dz\\surfaces_bliss\\data\\terrain\\en_grass1_nopx.paa",
        ca: "dz\\surfaces_bliss\\data\\terrain\\en_grass1_ca.paa",
        sat_rgb: SurfaceClass::Grass.rgb(),
    },
    Surface {
        name: "rock",
        nopx: "dz\\surfaces_bliss\\data\\terrain\\en_stones_nopx.paa",
        ca: "dz\\surfaces_bliss\\data\\terrain\\en_stones_ca.paa",
        sat_rgb: SurfaceClass::Rock.rgb(),
    },
    Surface {
        name: "forest",
        nopx: "dz\\surfaces_bliss\\data\\terrain\\en_forest_con_nopx.paa",
        ca: "dz\\surfaces_bliss\\data\\terrain\\en_forest_con_ca.paa",
        sat_rgb: SurfaceClass::ForestConifer.rgb(),
    },
    Surface {
        name: "soil",
        nopx: "dz\\surfaces_bliss\\data\\terrain\\en_soil_nopx.paa",
        ca: "dz\\surfaces_bliss\\data\\terrain\\en_soil_ca.paa",
        sat_rgb: SurfaceClass::Soil.rgb(),
    },
    Surface {
        name: "tarmac",
        nopx: "dz\\surfaces_bliss\\data\\terrain\\en_tarmac_old_nopx.paa",
        ca: "dz\\surfaces_bliss\\data\\terrain\\en_tarmac_old_ca.paa",
        sat_rgb: SurfaceClass::Tarmac.rgb(),
    },
];

/// The mask colour of a layer slot: black, red, green, blue at full alpha are slots 0 to 3, alpha 128 is slot 4
/// (Livonia's masks: the colour of an alpha 128 pixel is free, black is written). The game ignores that alpha on a
/// map's masks, so nothing is painted with it (see `generate::TARMAC_PAINTED`).
fn mask_rgba(slot: usize) -> [u8; 4] {
    match slot {
        1 => [255, 0, 0, 255],
        2 => [0, 255, 0, 255],
        3 => [0, 0, 255, 255],
        4 => [0, 0, 0, 128],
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
    /// The layer slots the mask uses, in slot order.
    used: Vec<usize>,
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

fn render_tile(
    hm: &Heightmap,
    grid: &TileGrid,
    map_size_m: f64,
    (tx, ty): (u32, u32),
    surfaces: &SurfaceGrid,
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
    let mut used = vec![false; SURFACES.len()];
    for py in 0..size {
        let y = north - (f64::from(py) - overlap + 0.5) * grid.px_m;
        for px in 0..size {
            let x = west + (f64::from(px) - overlap + 0.5) * grid.px_m;
            let here = hm.sample(x, y);
            let slot = surfaces.at(x, y).slot();
            if let Some(flag) = used.get_mut(slot) {
                *flag = true;
            }
            let seen = painted.as_ref().and_then(|pixels| {
                let at = usize::try_from(py * size + px).ok()?;
                pixels.get(at).copied().flatten()
            });
            if (0.0..=map_size_m).contains(&x) && (0.0..=map_size_m).contains(&y) {
                inside += 1;
                covered += u64::from(seen.is_some());
            }
            mask.put_pixel(px, py, image::Rgba(mask_rgba(slot)));
            if let Some(colour) = seen {
                // the image holds its own shadows: no baked shading
                sat.put_pixel(px, py, image::Rgb(bright(colour, brightness)));
                continue;
            }
            // Light baked shading: the game lights the terrain itself, and deeper shadows made rock faces
            // nearly black.
            let shade = 0.7 + 0.3 * here.hillshade();
            let rgb = SURFACES.get(slot).map_or([0; 3], |s| s.sat_rgb);
            let lit = |c: u8| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "the product is rounded and within 0..=255"
                )]
                let v = (f32::from(c) * shade).round().clamp(0.0, 255.0) as u8;
                v
            };
            sat.put_pixel(px, py, image::Rgb(rgb.map(lit)));
        }
    }
    Ok(TileImages {
        satellite: encode_png(&image::DynamicImage::ImageRgb8(sat)),
        mask: encode_png(&image::DynamicImage::ImageRgba8(mask)),
        used: used
            .iter()
            .enumerate()
            .filter_map(|(slot, flag)| flag.then_some(slot))
            .collect(),
        covered,
        inside,
    })
}

/// Builds satellite images, masks and tile materials for the whole map.
///
/// `land_size` is the material grid size (a multiple of 8); `prefix` is the world's in-game path, for
/// example `naves\worlds\berchtesgaden`; `surfaces` decides the ground of every position. Where `imagery`
/// covers a pixel, the satellite image shows it (times the project's brightness, without baked shading);
/// everywhere else the class colour with its shading.
///
/// # Errors
///
/// [`ImageryError`] if a position of the map cannot be converted.
pub fn build_layers(
    hm: &Heightmap,
    land_size: u32,
    prefix: &str,
    surfaces: &SurfaceGrid,
    imagery: Option<&TileImagery<'_>>,
) -> Result<LayerSet, ImageryError> {
    let map_size_m = f64::from(hm.size) * f64::from(hm.cell_m);
    let grid = tile_grid(map_size_m, land_size);
    let coords: Vec<(u32, u32)> = (0..grid.tiles_y)
        .flat_map(|ty| (0..grid.tiles_x).map(move |tx| (tx, ty)))
        .collect();
    let rendered: Vec<TileImages> = coords
        .par_iter()
        .map(|&tile| render_tile(hm, &grid, map_size_m, tile, surfaces, imagery))
        .collect::<Result<_, _>>()?;
    let (covered, inside) = rendered
        .iter()
        .fold((0_u64, 0_u64), |(c, i), t| (c + t.covered, i + t.inside));

    let mut materials = vec![String::new()];
    let mut files = Vec::with_capacity(coords.len() * 3);
    for (&(tx, ty), images) in coords.iter().zip(rendered) {
        materials.push(format!("{prefix}\\data\\layers\\p_{tx:03}-{ty:03}.rvmat"));
        files.push((
            format!("data/layers/s_{tx:03}_{ty:03}_lco.png"),
            images.satellite,
        ));
        files.push((
            format!("data/layers/m_{tx:03}_{ty:03}_lca.png"),
            images.mask,
        ));
        files.push((
            format!("data/layers/p_{tx:03}-{ty:03}.rvmat"),
            tile_material(&grid, tx, ty, prefix, &images.used).into_bytes(),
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
        materials,
        material_index,
        files,
        imagery_share,
    })
}
