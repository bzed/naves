// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Terrain layers: tile geometry, surface classification, satellite/mask images and tile materials.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::climate::Climate;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::imagery::{ImageryRaster, TileImagery, merge};
use naves_core::project::Project;
use naves_core::surface::{GroundLimits, SurfaceClass, SurfaceGrid, procedural_grid};
use naves_export::layers::{
    Materials, TileGrid, build_layers, climate_materials, missing_world_pack, tile_grid,
    tile_palette,
};

const PREFIX: &str = "naves\\worlds\\t";
/// The ground lines in map metres for these tests: bare ground above 1000 m, no snow.
const LIMITS: GroundLimits = GroundLimits {
    grass: 1000.0,
    snow: f32::INFINITY,
};

/// A flat heightmap of `size` vertices, 4 m apart.
fn flat(size: u32, height: f32) -> Heightmap {
    Heightmap {
        size,
        cell_m: 4.0,
        h: vec![height; (size * size) as usize],
    }
}

/// The layers of `hm` with the procedural ground.
fn layers(hm: &Heightmap, land_size: u32) -> naves_export::layers::LayerSet {
    build_layers(
        hm,
        land_size,
        PREFIX,
        &procedural_grid(hm, LIMITS),
        &Materials::TEMPERATE,
        None,
    )
    .unwrap()
}

fn file<'a>(files: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    &files
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no file {name}"))
        .1
}

#[test]
fn livonia_tile_geometry() {
    // Values observed in Livonia's tile materials and world (docs/formats/terrain-layers.md): 256 land
    // cells of 50 m, 8 cells per tile, 60 image pixels per cell.
    let g = tile_grid(12800.0, 256);
    assert_eq!((g.tiles_x, g.tiles_y), (32, 32));
    assert_eq!((g.tile_px, g.overlap_px), (512, 16));
    assert!((g.px_m - 400.0 / 480.0).abs() < 1e-9);
    // Livonia's f32 values are one ulp off the correctly rounded ones (an f32 near 30 resolves 2e-6).
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    assert!(close(g.aside(), 0.002_343_749_9));
    let (x00, y00) = g.uv_pos(0, 0);
    assert!(close(x00, 0.03125) && close(y00, 30.031_248));
    assert!(close(g.uv_pos(1, 0).0, -0.906_249_94));
    assert!(close(g.uv_pos(0, 1).1, 29.093_748));
}

#[test]
fn grid_follows_the_land_size() {
    let g = tile_grid(1600.0, 64);
    assert_eq!((g.tiles_x, g.tiles_y), (8, 8));
    // 25 m cells, 60 px per cell
    assert!((g.px_m - 25.0 / 60.0).abs() < 1e-9);
}

#[test]
fn every_land_cell_has_material() {
    let set = layers(&flat(256, 100.0), 32);
    assert_eq!(set.material_index.len(), 32 * 32);
    assert_eq!(set.materials[0], "");
    assert_eq!(set.materials.len(), 1 + 16);
    assert!(
        set.material_index
            .iter()
            .all(|&i| (1..set.materials.len()).contains(&usize::from(i)))
    );
}

#[test]
fn tiles_are_numbered_from_the_north() {
    let set = layers(&flat(256, 100.0), 32);
    // land rows are south first: row 0 is the southern tile row, which is tile row 3 (from the north)
    let south_west = set.material_index[0];
    let north_west = set.material_index[31 * 32];
    assert_eq!(
        set.materials[usize::from(south_west)],
        format!("{PREFIX}\\data\\layers\\p_000-003.rvmat")
    );
    assert_eq!(
        set.materials[usize::from(north_west)],
        format!("{PREFIX}\\data\\layers\\p_000-000.rvmat")
    );
    // all cells of one tile (8 x 8 land cells) share one material
    assert_eq!(set.material_index[7], south_west);
    assert_ne!(set.material_index[8], south_west);
}

#[test]
fn files_cover_every_tile() {
    let set = layers(&flat(256, 100.0), 32);
    for (tx, ty) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
        for name in [
            format!("data/layers/s_{tx:03}_{ty:03}_lco.png"),
            format!("data/layers/m_{tx:03}_{ty:03}_lca.png"),
            format!("data/layers/p_{tx:03}-{ty:03}.rvmat"),
        ] {
            assert!(set.files.iter().any(|(n, _)| *n == name), "missing {name}");
        }
    }
    assert_eq!(set.files.len(), 3 * 16);
}

#[test]
fn images_are_512_square_pngs() {
    let set = layers(&flat(256, 100.0), 64);
    for name in [
        "data/layers/s_000_000_lco.png",
        "data/layers/m_000_000_lca.png",
    ] {
        let img =
            image::load_from_memory_with_format(file(&set.files, name), image::ImageFormat::Png)
                .unwrap();
        assert_eq!((img.width(), img.height()), (512, 512), "{name}");
    }
}

#[test]
fn flat_ground_is_grass_in_the_mask() {
    let set = layers(&flat(256, 100.0), 64);
    let mask = image::load_from_memory(file(&set.files, "data/layers/m_000_000_lca.png"))
        .unwrap()
        .to_rgba8();
    let px = mask.get_pixel(256, 256);
    // Bohemia's sample: a tile with one layer is all black, red appears with the second layer, then green and blue
    assert_eq!(px.0, [0, 0, 0, 255], "grass is slot 0: black");
}

#[test]
fn rock_is_red_in_the_mask() {
    // a flat west and a 60 degree wall in its east part: the wall is bare rock, and grass keeps the larger share of
    // the tile, so rock takes slot 1. The heightmap has 256 vertices 4 m apart, so vertex 50 is 200 m.
    let mut hm = flat(256, 0.0);
    for row in 0..256usize {
        for col in 0..256usize {
            let x = col as f32 * 4.0;
            hm.h[row * 256 + col] = if x < 200.0 {
                100.0
            } else {
                100.0 + (x - 200.0) * 3.0_f32.sqrt()
            };
        }
    }
    // a 1024 m map of 4 x 4 tiles of 256 m: tile (0, 0) is the north-west one
    let set = layers(&hm, 32);
    let mask = image::load_from_memory(file(&set.files, "data/layers/m_000_000_lca.png"))
        .unwrap()
        .to_rgba8();
    let (px, py) = pixel_in(1024.0, (0, 0), 230.0, 900.0);
    assert_eq!(
        mask.get_pixel(px, py).0,
        [255, 0, 0, 255],
        "rock is slot 1: red"
    );
    let (px, py) = pixel_in(1024.0, (0, 0), 100.0, 900.0);
    assert_eq!(
        mask.get_pixel(px, py).0,
        [0, 0, 0, 255],
        "the flat ground is grass: slot 0"
    );
}

#[test]
fn rvmat_shape() {
    let set = layers(&flat(256, 100.0), 64);
    let text = String::from_utf8(file(&set.files, "data/layers/p_000-000.rvmat").to_vec()).unwrap();
    assert!(text.contains("PixelShaderID = \"TerrainX\";"));
    assert!(text.contains(&format!(
        "texture = \"{PREFIX}\\data\\layers\\s_000_000_lco.paa\";"
    )));
    assert!(text.contains(&format!(
        "texture = \"{PREFIX}\\data\\layers\\m_000_000_lca.paa\";"
    )));
    assert!(text.contains("en_grass1_nopx.paa") && text.contains("en_grass1_ca.paa"));
    // the flat test heightmap is 256 vertices of 4 m: a 1024 m map
    let aside = tile_grid(1024.0, 64).aside();
    assert!(
        text.contains(&format!("aside[] = {{{aside}, 0, 0}};")),
        "{text}"
    );
}

#[test]
fn output_is_deterministic() {
    let a = layers(&flat(256, 100.0), 64);
    let b = layers(&flat(256, 100.0), 64);
    assert_eq!(a.files, b.files);
    assert_eq!(a.material_index, b.material_index);
}

#[test]
fn nothing_grows_above_the_grass_limit() {
    // the class the whole tile is drawn with tells where the grass ends: its only material
    for (height, material, other) in [
        (900.0, "en_grass1_ca", "en_stones_ca"),
        (1100.0, "en_stones_ca", "en_grass1_ca"),
    ] {
        let set = layers(&flat(256, height), 32);
        let text = rvmat(&set, "000-000");
        assert!(text.contains(material), "{height} m: {text}");
        assert!(!text.contains(other), "{height} m: {text}");
    }
}

#[test]
fn every_class_has_its_mask_colour() {
    // a 1024 m map of 4 x 4 tiles, each tile four classes: the slot decides the colour of a mask pixel, in the
    // order of the tile's shares (the largest first), not the class
    let grid = SurfaceGrid::from_fn(64, 16.0, |col, _| match col % 16 {
        0..=7 => SurfaceClass::Grass,
        8..=11 => SurfaceClass::Rock,
        12..=14 => SurfaceClass::ForestConifer,
        _ => SurfaceClass::Soil,
    });
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &grid,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    // the shares per tile: grass half, rock a quarter, the conifer floor a fifth, soil the rest
    for (tx, ty) in [(0_u32, 0_u32), (1, 0), (0, 3), (3, 3)] {
        let tile = format!("{tx:03}_{ty:03}");
        let mask =
            image::load_from_memory(file(&set.files, &format!("data/layers/m_{tile}_lca.png")))
                .unwrap()
                .to_rgba8();
        let at = |local_x: f64| {
            let x = 256.0 * f64::from(tx) + local_x;
            let y = 1024.0 - 256.0 * f64::from(ty) - 40.0;
            let (px, py) = pixel_in(1024.0, (tx, ty), x, y);
            mask.get_pixel(px, py).0
        };
        assert_eq!(
            at(64.0),
            [0, 0, 0, 255],
            "grass is slot 0: black, tile {tile}"
        );
        assert_eq!(
            at(160.0),
            [255, 0, 0, 255],
            "rock is slot 1: red, tile {tile}"
        );
        assert_eq!(
            at(215.0),
            [0, 255, 0, 255],
            "the conifer floor is slot 2: green, tile {tile}"
        );
        assert_eq!(
            at(248.0),
            [0, 0, 255, 255],
            "soil is slot 3: blue, tile {tile}"
        );
    }
}

#[test]
fn every_class_has_a_material() {
    for climate in [Climate::Temperate, Climate::Cold, Climate::Dry] {
        let materials = Materials::of(climate);
        for class in SurfaceClass::ALL {
            assert!(
                materials.get(class).is_some(),
                "{} under {}",
                class.id(),
                climate.id()
            );
        }
    }
    let materials = Materials::TEMPERATE;
    let of = |class| {
        let material = materials.get(class).unwrap();
        (material.nopx, material.ca)
    };
    let bliss = "dz\\surfaces_bliss\\data\\terrain\\";
    assert_eq!(
        of(SurfaceClass::Grass),
        (
            format!("{bliss}en_grass1_nopx.paa").as_str(),
            format!("{bliss}en_grass1_ca.paa").as_str()
        )
    );
    // the classes that borrow a texture keep their own class on the satellite image
    assert_eq!(
        of(SurfaceClass::Scrub).0,
        format!("{bliss}en_grass1_nopx.paa")
    );
    assert_eq!(
        of(SurfaceClass::Settlement).1,
        format!("{bliss}en_soil_ca.paa")
    );
    // the meadow has no normal map of its own: it borrows the grass one
    assert_eq!(
        of(SurfaceClass::Meadow),
        (
            format!("{bliss}en_grass1_nopx.paa").as_str(),
            format!("{bliss}en_flowers1_ca.paa").as_str()
        )
    );
    // the worn tarmac of the Livonia pack (the game's `en_tarmac` has no texture files)
    assert_eq!(
        of(SurfaceClass::Tarmac).0,
        format!("{bliss}en_tarmac_old_nopx.paa")
    );
    // snow and sand come from the install's DLC packs; the Nasdara pack's prefix is `surfaces_takistan`
    assert_eq!(
        of(SurfaceClass::Snow).0,
        "dz\\surfaces_sakhal\\data\\terrain\\sakhal_snow_nopx.paa"
    );
    assert_eq!(
        of(SurfaceClass::Sand).1,
        "dz\\surfaces_takistan\\data\\terrain\\nasdara_sand_ca.paa"
    );
}

#[test]
fn a_missing_climate_material_falls_back_and_warns() {
    // a client install with the Livonia pack only: the Sakhal and Nasdara DLC folders are not there
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path();
    std::fs::create_dir_all(install.join("Addons")).unwrap();
    std::fs::write(install.join("Addons/surfaces_bliss.pbo"), "").unwrap();
    let ca = |materials: &Materials, class: SurfaceClass| {
        materials
            .get(class)
            .map(|material| material.ca)
            .unwrap_or_default()
    };
    let cold = climate_materials(Climate::Cold, Some(install));
    assert_eq!(
        ca(&cold.materials, SurfaceClass::Grass),
        ca(&Materials::TEMPERATE, SurfaceClass::Grass),
        "a class whose pack is missing takes the Livonia material"
    );
    let missing: Vec<&str> = cold.missing.iter().map(|pack| pack.addon).collect();
    assert_eq!(
        missing,
        ["DZ_Surfaces_Nasdara", "DZ_Surfaces_Sakhal"],
        "one entry per missing pack, sorted"
    );
    let sakhal = cold
        .missing
        .iter()
        .find(|pack| pack.addon == "DZ_Surfaces_Sakhal")
        .unwrap();
    assert_eq!(sakhal.pbo, "sakhal/Addons/surfaces_sakhal.pbo");
    assert!(
        sakhal.classes.contains(&SurfaceClass::Rock)
            && sakhal.classes.contains(&SurfaceClass::ForestConifer)
            && sakhal.classes.contains(&SurfaceClass::Snow),
        "the classes that lose their own texture: {:?}",
        sakhal.classes
    );
    // snow and sand are DLC surfaces in every climate, so their temperate material is missing as well: they take the
    // texture of their nearest class from the palette table, which is in the Livonia pack
    assert_eq!(
        ca(&cold.materials, SurfaceClass::Snow),
        "dz\\surfaces_bliss\\data\\terrain\\en_stones_ca.paa",
        "snow keeps the rock material"
    );
    assert_eq!(
        ca(&cold.materials, SurfaceClass::Sand),
        "dz\\surfaces_bliss\\data\\terrain\\en_soil_ca.paa",
        "sand keeps the soil material"
    );
    // and the build says what it drew
    let warnings = cold.warnings(
        &[
            SurfaceClass::Grass,
            SurfaceClass::Rock,
            SurfaceClass::ForestConifer,
            SurfaceClass::Snow,
            SurfaceClass::Sand,
        ]
        .into(),
    );
    assert!(
        warnings.iter().any(|w| w.contains("DZ_Surfaces_Sakhal")
            && w.contains("snow is drawn with en_stones")
            && w.contains("rock is drawn with en_stones")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("DZ_Surfaces_Nasdara") && w.contains("sand is drawn with en_soil")),
        "{warnings:?}"
    );

    // with every pack installed the climate's own materials are used
    std::fs::create_dir_all(install.join("sakhal/Addons")).unwrap();
    std::fs::write(install.join("sakhal/Addons/surfaces_sakhal.pbo"), "").unwrap();
    std::fs::create_dir_all(install.join("nasdara/addons")).unwrap();
    std::fs::write(install.join("nasdara/addons/surfaces_nasdara.pbo"), "").unwrap();
    let cold = climate_materials(Climate::Cold, Some(install));
    assert!(cold.missing.is_empty(), "{:?}", cold.missing);
    assert_eq!(
        ca(&cold.materials, SurfaceClass::Grass),
        "dz\\surfaces_sakhal\\data\\terrain\\sakhal_grass_green_ca.paa"
    );
    // no install known: nothing is checked
    let unchecked = climate_materials(Climate::Cold, None);
    assert_eq!(unchecked.missing, Vec::new());
}

#[test]
fn a_missing_dlc_pack_leaves_no_missing_texture() {
    // an install with the Livonia pack only: a temperate map with snow and sand on it
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path();
    std::fs::create_dir_all(install.join("Addons")).unwrap();
    std::fs::write(install.join("Addons/surfaces_bliss.pbo"), "").unwrap();
    let materials = climate_materials(Climate::Temperate, Some(install)).materials;
    let grid = column_bands(|col| {
        if col < 32 {
            SurfaceClass::Snow
        } else {
            SurfaceClass::Sand
        }
    });
    let set = build_layers(&flat(256, 100.0), 32, PREFIX, &grid, &materials, None).unwrap();
    let bliss = "dz\\surfaces_bliss\\data\\terrain\\";
    // the western tiles are snow, the eastern ones sand
    let snow = rvmat(&set, "000-000");
    assert!(
        snow.contains(&format!("texture = \"{bliss}en_stones_ca.paa\";")),
        "snow is drawn with the rock texture: {snow}"
    );
    let sand = rvmat(&set, "002-000");
    assert!(
        sand.contains(&format!("texture = \"{bliss}en_soil_ca.paa\";")),
        "sand is drawn with the soil texture: {sand}"
    );
    for (name, bytes) in &set.files {
        if !name.contains(".rvmat") {
            continue;
        }
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            !text.contains("sakhal") && !text.contains("nasdara"),
            "no tile names a texture of a pack the install lacks ({name}): {text}"
        );
    }
    // so the world requires the Livonia pack alone
    assert_eq!(
        set.addons.iter().copied().collect::<Vec<_>>(),
        ["DZ_Surfaces_Bliss"]
    );
    let addons: Vec<&str> = set.addons.iter().copied().collect();
    let config = naves_export::config::world_config_with(
        &Project::new("Berchtesgaden", 47.585, 12.965, 2000.0),
        &flat(256, 100.0),
        false,
        &[],
        &addons,
    );
    assert!(
        !config.contains("DZ_Surfaces_Sakhal") && !config.contains("DZ_Surfaces_Nasdara"),
        "requiredAddons names no pack the install lacks: {config}"
    );
}

#[test]
fn a_climate_warns_about_a_missing_pack_only_where_the_map_uses_it() {
    // an install with the Livonia pack only: no sakhal/, no nasdara/. A temperate map of grass and rock names no
    // texture of either pack, so neither pack is worth a warning on it
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path();
    std::fs::create_dir_all(install.join("Addons")).unwrap();
    std::fs::write(install.join("Addons/surfaces_bliss.pbo"), "").unwrap();
    let used = |classes: &[SurfaceClass]| classes.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(
        climate_materials(Climate::Temperate, Some(install))
            .warnings(&used(&[SurfaceClass::Grass, SurfaceClass::Rock])),
        Vec::<String>::new(),
        "no tile uses snow or sand"
    );
    // a map with a glacier on it does name the Sakhal pack's snow, and only that class
    let warnings = climate_materials(Climate::Temperate, Some(install))
        .warnings(&used(&[SurfaceClass::Grass, SurfaceClass::Snow]));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("DZ_Surfaces_Sakhal")
            && warnings[0].contains("snow is drawn with en_stones"),
        "{warnings:?}"
    );
    assert!(
        !warnings[0].contains("DZ_Surfaces_Nasdara") && !warnings[0].contains("sand is drawn with"),
        "a class no tile uses is not named: {warnings:?}"
    );
    // a cold map without the Sakhal pack names the classes it has of that pack, and not those it does not
    let warnings = climate_materials(Climate::Cold, Some(install))
        .warnings(&used(&[SurfaceClass::Grass, SurfaceClass::Meadow]));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("grass is drawn with en_grass1")
            && warnings[0].contains("meadow is drawn with")
            && !warnings[0].contains("rock is drawn with")
            && !warnings[0].contains("snow is drawn with"),
        "{warnings:?}"
    );
    // every class of the pack still falls back, whatever the map uses
    let cold = climate_materials(Climate::Cold, Some(install));
    let sakhal = cold
        .missing
        .iter()
        .find(|pack| pack.addon == "DZ_Surfaces_Sakhal")
        .unwrap();
    assert!(
        sakhal.classes.contains(&SurfaceClass::Rock)
            && sakhal.classes.contains(&SurfaceClass::Snow),
        "the mapping itself stays complete: {:?}",
        sakhal.classes
    );
}

#[test]
fn a_cold_or_dry_build_says_when_the_world_pack_is_missing() {
    // the world class of the climate comes from the DLC folder (`sakhal/Addons/worlds_sakhal.ebo`,
    // `nasdara/addons/worlds_nasdara.ebo`); without it the client cannot load the world at all, which is worth
    // more than the material warning that a missing surface pack gives
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path();
    std::fs::create_dir_all(install.join("Addons")).unwrap();
    std::fs::write(install.join("Addons/surfaces_bliss.pbo"), "").unwrap();
    // the temperate world class (Enoch) ships with the game: nothing to check, and a folder that is no DayZ install
    // (no Addons/) is not checked either
    assert_eq!(missing_world_pack(Climate::Temperate, install), None);
    let no_install = tempfile::tempdir().unwrap();
    assert_eq!(missing_world_pack(Climate::Cold, no_install.path()), None);
    // a cold build without the Sakhal folder names the climate, the folder and the addon, and what it costs
    let cold = missing_world_pack(Climate::Cold, install).unwrap();
    for wanted in [
        "cold",
        "sakhal/Addons/worlds_sakhal.ebo",
        "DZ_Worlds_Sakhal",
        "client",
    ] {
        assert!(cold.contains(wanted), "{wanted} is not in {cold}");
    }
    assert!(!cold.contains("nasdara"), "{cold}");
    // and a dry build without the Nasdara one
    let dry = missing_world_pack(Climate::Dry, install).unwrap();
    assert!(
        dry.contains("dry")
            && dry.contains("nasdara/addons/worlds_nasdara.ebo")
            && dry.contains("DZ_Worlds_Nasdara"),
        "{dry}"
    );
    // the pack that is there is not reported
    std::fs::create_dir_all(install.join("sakhal/Addons")).unwrap();
    std::fs::write(install.join("sakhal/Addons/worlds_sakhal.ebo"), "").unwrap();
    assert_eq!(missing_world_pack(Climate::Cold, install), None);
    assert!(missing_world_pack(Climate::Dry, install).is_some());
}

#[test]
fn rvmat_lists_the_palette_of_the_tile() {
    // a tile of grass and rock only: two slots, the other two stay empty
    let grid = column_bands(|col| {
        if col < 8 {
            SurfaceClass::Grass
        } else {
            SurfaceClass::Rock
        }
    });
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &grid,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let text = rvmat(&set, "000-000");
    let dir = "dz\\surfaces_bliss\\data\\terrain\\";
    for (slot, name) in ["en_grass1", "en_stones"].iter().enumerate() {
        let first = 3 + 2 * slot;
        for (stage, suffix) in [(first, "nopx"), (first + 1, "ca")] {
            let want =
                format!("class Stage{stage} {{\n    texture = \"{dir}{name}_{suffix}.paa\";");
            assert!(text.contains(&want), "stage {stage}: {text}");
        }
    }
    for stage in 7..=14 {
        let want = format!("class Stage{stage} {{\n    texture = \"\";");
        assert!(
            text.contains(&want),
            "stage {stage} must stay empty: {text}"
        );
    }
}

#[test]
fn baked_shading_stays_light() {
    // a steep wall that falls to the east: it faces east, away from the north-west sun
    let mut hm = flat(256, 0.0);
    for row in 0..256usize {
        for col in 0..256usize {
            hm.h[row * 256 + col] = ((255 - col) as f32) * 4.0 * 3.0_f32.sqrt();
        }
    }
    let rock = SurfaceClass::Rock.rgb();
    let set = build_layers(
        &hm,
        32,
        PREFIX,
        &SurfaceGrid::from_fn(64, 16.0, |_, _| SurfaceClass::Rock),
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let sat = image::load_from_memory(file(&set.files, "data/layers/s_000_000_lco.png"))
        .unwrap()
        .to_rgb8();
    for (got, class) in sat.get_pixel(256, 256).0.iter().zip(rock) {
        assert!(
            f32::from(*got) >= f32::from(class) * 0.7 - 1.0,
            "pixel channel {got} is darker than 70 % of {class}"
        );
    }
}

// ---- per-tile palettes ----

#[test]
fn four_classes_fill_four_slots() {
    // the mask pixels of a tile per class, the largest count first; four classes fit, so nothing is merged
    let counts = BTreeMap::from([
        (SurfaceClass::Soil, 500),
        (SurfaceClass::Grass, 900),
        (SurfaceClass::Rock, 300),
        (SurfaceClass::ForestConifer, 700),
    ]);
    let (palette, merged) = tile_palette(&counts, &BTreeMap::new(), 0);
    assert_eq!(
        palette.slots,
        [
            Some(SurfaceClass::Grass),
            Some(SurfaceClass::ForestConifer),
            Some(SurfaceClass::Soil),
            Some(SurfaceClass::Rock),
        ]
    );
    assert!(merged.is_empty(), "{merged:?}");
}

#[test]
fn a_tile_with_two_classes_leaves_slots_two_and_three_empty() {
    let counts = BTreeMap::from([(SurfaceClass::Snow, 40), (SurfaceClass::Rock, 5_000)]);
    let (palette, merged) = tile_palette(&counts, &BTreeMap::new(), 0);
    assert_eq!(
        palette.slots,
        [
            Some(SurfaceClass::Rock),
            Some(SurfaceClass::Snow),
            None,
            None,
        ]
    );
    assert!(merged.is_empty(), "{merged:?}");
}

/// A tile's classes, one pixel each, for the tie and merge rules.
fn equal(classes: &[SurfaceClass]) -> BTreeMap<SurfaceClass, u32> {
    classes.iter().map(|class| (*class, 10)).collect()
}

#[test]
fn five_equal_classes_merge_the_rarest_by_the_table() {
    // five classes with the same count: the four that come first in `SurfaceClass::ALL` take the slots, and the
    // meadow follows the fixed table to grass, which has slot 0
    let (palette, merged) = tile_palette(
        &equal(&[
            SurfaceClass::Meadow,
            SurfaceClass::Soil,
            SurfaceClass::ForestConifer,
            SurfaceClass::Rock,
            SurfaceClass::Grass,
        ]),
        &BTreeMap::new(),
        0,
    );
    assert_eq!(
        palette.slots,
        [
            Some(SurfaceClass::Grass),
            Some(SurfaceClass::Rock),
            Some(SurfaceClass::ForestConifer),
            Some(SurfaceClass::Soil),
        ]
    );
    assert_eq!(merged.len(), 1, "{merged:?}");
    assert_eq!(
        merged.get(&SurfaceClass::Meadow),
        Some(&SurfaceClass::Grass)
    );

    // a target that is not in the palette is followed again: sand goes to soil, soil has no table row, so the
    // chain ends in slot 0
    let (palette, merged) = tile_palette(
        &equal(&[
            SurfaceClass::Sand,
            SurfaceClass::Snow,
            SurfaceClass::Meadow,
            SurfaceClass::Rock,
            SurfaceClass::Grass,
        ]),
        &BTreeMap::new(),
        0,
    );
    assert_eq!(
        palette.slots,
        [
            Some(SurfaceClass::Grass),
            Some(SurfaceClass::Rock),
            Some(SurfaceClass::Meadow),
            Some(SurfaceClass::Snow),
        ]
    );
    assert_eq!(merged.get(&SurfaceClass::Sand), Some(&SurfaceClass::Grass));

    // the two forest floors point at each other: the cycle ends in slot 0 as well
    let (palette, merged) = tile_palette(
        &equal(&[
            SurfaceClass::ForestDeciduous,
            SurfaceClass::Meadow,
            SurfaceClass::Soil,
            SurfaceClass::Rock,
            SurfaceClass::Grass,
        ]),
        &BTreeMap::new(),
        0,
    );
    assert_eq!(
        palette.slots,
        [
            Some(SurfaceClass::Grass),
            Some(SurfaceClass::Rock),
            Some(SurfaceClass::Soil),
            Some(SurfaceClass::Meadow),
        ]
    );
    assert_eq!(
        merged.get(&SurfaceClass::ForestDeciduous),
        Some(&SurfaceClass::Grass)
    );
}

/// A 1024 m map of 4 × 4 tiles (cells of 16 m), classed by column bands from the west.
fn column_bands(f: impl Fn(u32) -> SurfaceClass + Sync) -> SurfaceGrid {
    SurfaceGrid::from_fn(64, 16.0, |col, _| f(col))
}

/// The text of a tile material of `set`.
fn rvmat(set: &naves_export::layers::LayerSet, tile: &str) -> String {
    String::from_utf8(file(&set.files, &format!("data/layers/p_{tile}.rvmat")).to_vec()).unwrap()
}

#[test]
fn each_tile_writes_its_own_palette() {
    // grass west of the middle of the map, rock east of it: the two tiles at the seam hold both classes and pick
    // their own order, and the tiles away from it hold one class each
    let grid = column_bands(|col| {
        if col < 32 {
            SurfaceClass::Grass
        } else {
            SurfaceClass::Rock
        }
    });
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &grid,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let bliss = "dz\\surfaces_bliss\\data\\terrain\\";
    let stage = |slot: usize, texture: &str| {
        format!(
            "class Stage{} {{\n    texture = \"{texture}\";",
            3 + 2 * slot
        )
    };
    let grass = stage(0, &format!("{bliss}en_grass1_nopx.paa"));
    let rock = stage(0, &format!("{bliss}en_stones_nopx.paa"));
    // the west tile: grass only, so three slots stay empty
    let west = rvmat(&set, "000-000");
    assert!(west.contains(&grass), "{west}");
    assert!(!west.contains("en_stones"), "{west}");
    for slot in 1..=3 {
        assert!(west.contains(&stage(slot, "")), "slot {slot}: {west}");
    }
    // the east tile: rock only
    let east = rvmat(&set, "003-000");
    assert!(east.contains(&rock), "{east}");
    assert!(!east.contains("en_grass1"), "{east}");
    // the two tiles at the seam: grass has the larger share in the first, rock in the second
    let seam_west = rvmat(&set, "001-000");
    assert!(seam_west.contains(&grass), "{seam_west}");
    assert!(
        seam_west.contains(&stage(1, &format!("{bliss}en_stones_nopx.paa"))),
        "{seam_west}"
    );
    let seam_east = rvmat(&set, "002-000");
    assert!(seam_east.contains(&rock), "{seam_east}");
    assert!(
        seam_east.contains(&stage(1, &format!("{bliss}en_grass1_nopx.paa"))),
        "{seam_east}"
    );
}

#[test]
fn the_mask_colour_follows_the_tile_slot() {
    // rock is the rarer class in the west tile and the common one in the second tile
    let grid = column_bands(|col| {
        if (0..=4).contains(&col) || (16..=27).contains(&col) {
            SurfaceClass::Rock
        } else {
            SurfaceClass::Grass
        }
    });
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &grid,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let mask = |tile: &str| {
        image::load_from_memory(file(&set.files, &format!("data/layers/m_{tile}_lca.png")))
            .unwrap()
            .to_rgba8()
    };
    let at = |tile: (u32, u32), x: f64, y: f64| {
        let (px, py) = pixel_in(1024.0, tile, x, y);
        mask(&format!("{:03}_{:03}", tile.0, tile.1))
            .get_pixel(px, py)
            .0
    };
    // the same class, two tiles, two colours: red where it is the second class, black where it is the first
    assert_eq!(
        at((0, 0), 40.0, 900.0),
        [255, 0, 0, 255],
        "rock in the west tile"
    );
    assert_eq!(
        at((1, 0), 300.0, 900.0),
        [0, 0, 0, 255],
        "rock in the second tile"
    );
    assert_eq!(
        at((0, 0), 200.0, 900.0),
        [0, 0, 0, 255],
        "grass in the west tile"
    );
    assert_eq!(
        at((1, 0), 500.0, 900.0),
        [255, 0, 0, 255],
        "grass in the second tile"
    );
}

/// The integer global mask coordinate of image pixel (`px`, `py`) of tile (`tx`, `ty`), `ty` counted from the north:
/// the column from the west and the row from the north, negative in the overlap west and north of the map.
fn global_pixel(g: &TileGrid, (tx, ty): (u32, u32), px: u32, py: u32) -> (i64, i64) {
    let step = i64::from(g.tile_px - 2 * g.overlap_px);
    let overlap = i64::from(g.overlap_px);
    (
        i64::from(tx) * step + i64::from(px) - overlap,
        i64::from(ty) * step + i64::from(py) - overlap,
    )
}

/// The class of the cell under the centre of the mask pixel (`gx`, `gy`) of a map `map_m` metres wide.
fn class_under(grid: &SurfaceGrid, g: &TileGrid, map_m: f64, (gx, gy): (i64, i64)) -> SurfaceClass {
    grid.at(
        (gx as f64 + 0.5) * g.px_m,
        map_m - (gy as f64 + 0.5) * g.px_m,
    )
}

/// The mask colour of a layer slot: black, red, green and blue at full alpha.
fn mask_colour(slot: usize) -> [u8; 4] {
    [
        [0, 0, 0, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
    ]
    .get(slot)
    .copied()
    .unwrap_or_else(|| panic!("no slot {slot}"))
}

/// A 1024 m map of 4 x 4 tiles, cells of 16 m: a rock block in the middle with a frame of soil around it, forest west
/// of the middle and grass east of it, a meadow inside the rock, a tarmac square in the north-west tile and a snow
/// patch in the south-east one. The rock and soil borders cross the tile seams both ways.
fn mixed_ground() -> SurfaceGrid {
    SurfaceGrid::from_fn(64, 16.0, |col, row| {
        if (2..=6).contains(&col) && (54..=58).contains(&row) {
            SurfaceClass::Tarmac
        } else if (56..=59).contains(&col) && (4..=7).contains(&row) {
            SurfaceClass::Snow
        } else if (29..=32).contains(&col) && (29..=32).contains(&row) {
            SurfaceClass::Meadow
        } else if (20..=40).contains(&col) && (20..=40).contains(&row) {
            SurfaceClass::Rock
        } else if (16..=44).contains(&col) && (16..=44).contains(&row) {
            SurfaceClass::Soil
        } else if col < 30 {
            SurfaceClass::ForestConifer
        } else {
            SurfaceClass::Grass
        }
    })
}

#[test]
fn masks_follow_cell_classes() {
    // The oracle for the mask: every pixel of every tile has the colour of the slot that its tile gives the class of
    // the cell under the pixel's centre, and the tile's palette comes from the classes of its own pixels.
    let map_m = 1024.0;
    let ground = mixed_ground();
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &ground,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let g = tile_grid(map_m, 32);
    assert_eq!((g.tiles_x, g.tiles_y), (4, 4));
    let mut with_merges = 0;
    for ty in 0..g.tiles_y {
        for tx in 0..g.tiles_x {
            let tile = (tx, ty);
            let classes: Vec<((u32, u32), SurfaceClass)> = (0..g.tile_px)
                .flat_map(|py| (0..g.tile_px).map(move |px| (px, py)))
                .map(|(px, py)| {
                    (
                        (px, py),
                        class_under(&ground, &g, map_m, global_pixel(&g, tile, px, py)),
                    )
                })
                .collect();
            let counts: BTreeMap<SurfaceClass, u32> =
                classes.iter().fold(BTreeMap::new(), |mut all, (_, class)| {
                    *all.entry(*class).or_insert(0) += 1;
                    all
                });
            let (palette, merged) = tile_palette(&counts, &BTreeMap::new(), 0);
            with_merges += usize::from(!merged.is_empty());
            // a class the palette has no slot for is drawn with the class it is merged into
            let slot = |class: SurfaceClass| {
                let drawn = if palette.slots.contains(&Some(class)) {
                    class
                } else {
                    *merged.get(&class).unwrap_or_else(|| {
                        panic!(
                            "{class:?} is in neither the palette nor the merges of tile {tile:?}"
                        )
                    })
                };
                palette
                    .slots
                    .iter()
                    .position(|slot| *slot == Some(drawn))
                    .unwrap_or_else(|| panic!("{drawn:?} has no slot in tile {tile:?}"))
            };
            let mask = image::load_from_memory(file(
                &set.files,
                &format!("data/layers/m_{tx:03}_{ty:03}_lca.png"),
            ))
            .unwrap()
            .to_rgba8();
            assert_eq!(mask.dimensions(), (g.tile_px, g.tile_px), "tile {tile:?}");
            for ((px, py), class) in classes {
                assert_eq!(
                    mask.get_pixel(px, py).0,
                    mask_colour(slot(class)),
                    "tile {tile:?} pixel ({px}, {py}) is {}",
                    class.id()
                );
            }
        }
    }
    assert!(
        with_merges > 0,
        "no tile has more than four classes, so the merge map stays untested"
    );
}

#[test]
fn merges_are_counted() {
    // five classes on every tile, the meadow the rarest (a small patch inside the rock band): it is drawn as
    // grass, which has slot 1. The four other bands are far enough apart that moving the patch from one to the
    // other cannot change the order of the slots.
    fn bands(meadow: SurfaceClass, col: u32, row: u32) -> SurfaceClass {
        if row.is_multiple_of(16) && (0..=1).contains(&(col % 16)) {
            return meadow;
        }
        match row % 16 {
            13..=15 | 0..=3 => SurfaceClass::Rock,
            4..=7 => SurfaceClass::Grass,
            8..=10 => SurfaceClass::ForestConifer,
            _ => SurfaceClass::Soil,
        }
    }
    let with_meadow =
        SurfaceGrid::from_fn(64, 16.0, |col, row| bands(SurfaceClass::Meadow, col, row));
    let as_grass = SurfaceGrid::from_fn(64, 16.0, |col, row| bands(SurfaceClass::Grass, col, row));
    let merged_set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &with_meadow,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let plain_set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &as_grass,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    // the mask and the tile materials do not depend on the merged class, the satellite image does
    for ((name, merged_bytes), (plain_name, plain_bytes)) in
        merged_set.files.iter().zip(&plain_set.files)
    {
        assert_eq!(name, plain_name);
        if !name.ends_with("_lco.png") {
            assert_eq!(merged_bytes, plain_bytes, "{name}");
        }
    }
    let mut differing = 0_u64;
    for tx in 0..4 {
        for ty in 0..4 {
            let tile = format!("{tx:03}_{ty:03}");
            let sat_with = sat_png(&merged_set, &tile);
            let sat_without = sat_png(&plain_set, &tile);
            differing += sat_with
                .pixels()
                .zip(sat_without.pixels())
                .filter(|(a, b)| a != b)
                .count() as u64;
        }
    }
    assert!(differing > 0, "the meadow must cover some pixels");
    assert_eq!(
        merged_set.merged.get(&SurfaceClass::Meadow),
        Some(&differing)
    );
    assert_eq!(merged_set.merged.len(), 1, "{:?}", merged_set.merged);
    assert!(plain_set.merged.is_empty(), "{:?}", plain_set.merged);
}

// ---- imagery ----

/// A project whose map is the 1024 m square of `flat(256, ..)`.
fn imagery_project() -> Project {
    let mut p = Project::new("t", 47.0, 12.0, 2048.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.imagery.brightness = 1.0; // the tests compare colours exactly
    p
}

/// A raster over (a part of) the map; `colour` gets the map position in metres.
fn raster_over(
    p: &Project,
    (x0, y0, x1, y1): (f64, f64, f64, f64),
    colour: impl Fn(f64, f64) -> Option<[u8; 3]>,
) -> ImageryRaster {
    let geo = MapGeo::new(p).unwrap();
    // the box of the part given in map metres, in degrees
    let corner = |x: f64, y: f64| geo.to_geo(x, y).unwrap();
    let (lat_a, lon_a) = corner(x0, y0);
    let (lat_b, lon_b) = corner(x1, y1);
    ImageryRaster::from_fn(
        lon_a.min(lon_b) - 0.0004,
        lat_a.min(lat_b) - 0.0004,
        lon_a.max(lon_b) + 0.0004,
        lat_a.max(lat_b) + 0.0004,
        1e-4,
        |lat, lon| {
            let (x, y) = geo.to_map(lat, lon).unwrap();
            if x < x0 || x > x1 || y < y0 || y > y1 {
                return None;
            }
            colour(x, y)
        },
    )
}

fn sat_png(set: &naves_export::layers::LayerSet, tile: &str) -> image::RgbImage {
    image::load_from_memory(file(&set.files, &format!("data/layers/s_{tile}_lco.png")))
        .unwrap()
        .to_rgb8()
}

fn with_imagery(
    hm: &Heightmap,
    p: &Project,
    rasters: Vec<ImageryRaster>,
) -> naves_export::layers::LayerSet {
    let (composite, _) = merge(rasters, p).unwrap();
    let imagery = TileImagery {
        composite: &composite,
        project: p,
    };
    build_layers(
        hm,
        32,
        PREFIX,
        &procedural_grid(hm, LIMITS),
        &Materials::TEMPERATE,
        Some(&imagery),
    )
    .unwrap()
}

#[test]
fn no_imagery_is_todays_image() {
    let hm = flat(256, 100.0);
    let p = imagery_project();
    let plain = layers(&hm, 32);
    // imagery that covers nothing leaves the picture as it was
    let set = with_imagery(&hm, &p, Vec::new());
    assert_eq!(set.files, plain.files);
    assert!(set.imagery_share.abs() < 1e-12);
}

#[test]
fn imagery_replaces_class_colour_without_shading() {
    // a steep wall falling to the east: shaded and rock coloured without imagery
    let mut hm = flat(256, 0.0);
    for row in 0..256usize {
        for col in 0..256usize {
            hm.h[row * 256 + col] = ((255 - col) as f32) * 4.0 * 3.0_f32.sqrt();
        }
    }
    let p = imagery_project();
    let r = raster_over(&p, (-50.0, -50.0, 1074.0, 1074.0), |_, _| {
        Some([90, 120, 60])
    });
    let set = with_imagery(&hm, &p, vec![r]);
    let sat = sat_png(&set, "000_000");
    assert_eq!(sat.get_pixel(256, 256).0, [90, 120, 60]);
    assert!(
        (set.imagery_share - 1.0).abs() < 1e-9,
        "{}",
        set.imagery_share
    );
}

#[test]
fn uncovered_pixels_fall_back() {
    let hm = flat(256, 100.0);
    let p = imagery_project();
    // the western half only
    let r = raster_over(&p, (-50.0, -50.0, 512.0, 1074.0), |_, _| {
        Some([200, 10, 10])
    });
    let set = with_imagery(&hm, &p, vec![r]);
    let plain = layers(&hm, 32);
    // tile (3, 0) is in the east: unchanged, bit for bit
    assert_eq!(
        file(&set.files, "data/layers/s_003_000_lco.png"),
        file(&plain.files, "data/layers/s_003_000_lco.png")
    );
    // tile (0, 0) is in the west: the imagery
    assert_eq!(
        sat_png(&set, "000_000").get_pixel(256, 256).0,
        [200, 10, 10]
    );
    assert!(
        (set.imagery_share - 0.5).abs() < 0.02,
        "{}",
        set.imagery_share
    );
}

#[test]
fn brightness_is_applied_and_clamped() {
    let hm = flat(256, 100.0);
    let mut p = imagery_project();
    p.imagery.brightness = 1.5;
    let r = raster_over(&p, (-50.0, -50.0, 1074.0, 1074.0), |_, _| {
        Some([100, 200, 40])
    });
    let set = with_imagery(&hm, &p, vec![r]);
    assert_eq!(
        sat_png(&set, "000_000").get_pixel(256, 256).0,
        [150, 255, 60]
    );
}

/// The tile and pixel that hold the map position (`x`, `y`) in tile (`tx`, `ty`), `ty` counted from the north.
fn pixel_in(map_m: f64, (tx, ty): (u32, u32), x: f64, y: f64) -> (u32, u32) {
    let g = tile_grid(map_m, 32);
    let tile_m = f64::from(g.tile_px - 2 * g.overlap_px) * g.px_m;
    let overlap = f64::from(g.overlap_px);
    let west = f64::from(tx) * tile_m;
    let north = map_m - f64::from(ty) * tile_m;
    (
        ((x - west) / g.px_m + overlap).floor() as u32,
        ((north - y) / g.px_m + overlap).floor() as u32,
    )
}

#[test]
fn marked_pixel_lands_on_the_tile_position() {
    let hm = flat(256, 100.0);
    let p = imagery_project();
    let marker = |x: f64, y: f64| {
        let inside = (x - 509.0).abs() < 15.0 && (y - 300.0).abs() < 15.0;
        Some(if inside { [250, 10, 10] } else { [50, 60, 70] })
    };
    let r = raster_over(&p, (-50.0, -50.0, 1074.0, 1074.0), marker);
    let set = with_imagery(&hm, &p, vec![r]);
    // (509, 300) is 3 m west of the border between the tile columns 1 and 2: in the overlap of both
    let west_tile = pixel_in(1024.0, (1, 2), 509.0, 300.0);
    let east_tile = pixel_in(1024.0, (2, 2), 509.0, 300.0);
    assert!(
        west_tile.0 < 512 && east_tile.0 < 512,
        "{west_tile:?} {east_tile:?}"
    );
    let a = sat_png(&set, "001_002")
        .get_pixel(west_tile.0, west_tile.1)
        .0;
    let b = sat_png(&set, "002_002")
        .get_pixel(east_tile.0, east_tile.1)
        .0;
    assert_eq!(a, [250, 10, 10], "tile 1");
    assert_eq!(b, [250, 10, 10], "tile 2");
    // 20 m away from the marker: the background, which proves that it is not everywhere
    let off = pixel_in(1024.0, (1, 2), 509.0 - 60.0, 300.0);
    assert_eq!(
        sat_png(&set, "001_002").get_pixel(off.0, off.1).0,
        [50, 60, 70]
    );
}

/// A 1024 m map of 4 x 4 tiles, cells of 16 m, all of the conifer floor.
fn forest() -> SurfaceGrid {
    SurfaceGrid::from_fn(64, 16.0, |_, _| SurfaceClass::ForestConifer)
}

#[test]
fn a_tile_of_one_class_lists_only_its_material() {
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &forest(),
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    // one class on every tile: the material has one layer and five empty ones
    let text = rvmat(&set, "001-001");
    let dir = "dz\\surfaces_bliss\\data\\terrain\\";
    assert!(
        text.contains(&format!(
            "class Stage3 {{\n    texture = \"{dir}en_forest_con_nopx.paa\";"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "class Stage4 {{\n    texture = \"{dir}en_forest_con_ca.paa\";"
        )),
        "{text}"
    );
    for stage in 5..=14 {
        assert!(
            text.contains(&format!("class Stage{stage} {{\n    texture = \"\";")),
            "stage {stage} stays empty: {text}"
        );
    }
    // and every mask pixel is slot 0's colour: black
    for tile in ["000_000", "001_000", "000_001", "001_001"] {
        let mask =
            image::load_from_memory(file(&set.files, &format!("data/layers/m_{tile}_lca.png")))
                .unwrap()
                .to_rgba8();
        assert!(
            mask.pixels().all(|px| px.0 == [0, 0, 0, 255]),
            "tile {tile} has a pixel that is not slot 0"
        );
    }
}

/// The conifer floor of `forest`, with a tarmac square inside the north-west tile (a map of 1024 m, tiles of 256 m):
/// 64 x 64 cells of 16 m, the square at x 128..224 m and y 896..992 m, clear of every tile edge.
fn with_tarmac() -> SurfaceGrid {
    SurfaceGrid::from_fn(64, 16.0, |col, row| {
        if (8..14).contains(&col) && (56..62).contains(&row) {
            SurfaceClass::Tarmac
        } else {
            SurfaceClass::ForestConifer
        }
    })
}

#[test]
fn a_tile_with_tarmac_lists_the_tarmac_textures_and_selects_them_in_its_mask() {
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &with_tarmac(),
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let dir = "dz\\surfaces_bliss\\data\\terrain\\";
    // tile (0, 0) counts from the north-west and holds the tarmac: the conifer floor has the larger share, so the
    // tarmac takes slot 1
    let with = rvmat(&set, "000-000");
    for (stage, suffix) in [(5, "nopx"), (6, "ca")] {
        let want = format!(
            "class Stage{stage} {{\n    texture = \"{dir}en_tarmac_old_{suffix}.paa\";\n    texGen = {};",
            stage - 4
        );
        assert!(with.contains(&want), "stage {stage}: {with}");
    }
    for stage in [7, 8, 9, 10] {
        let want = format!("class Stage{stage} {{\n    texture = \"\";");
        assert!(with.contains(&want), "stage {stage} stays empty: {with}");
    }
    // the mask has slot 1's colour on the tarmac: red
    let mask = image::load_from_memory(file(&set.files, "data/layers/m_000_000_lca.png"))
        .unwrap()
        .to_rgba8();
    // cells (8..14, 56..62) are x 128..224 m, y 896..992 m
    let (px, py) = pixel_in(1024.0, (0, 0), 176.0, 944.0);
    assert_eq!(
        mask.get_pixel(px, py).0,
        [255, 0, 0, 255],
        "tarmac is slot 1"
    );
    let (px, py) = pixel_in(1024.0, (0, 0), 40.0, 900.0);
    assert_eq!(
        mask.get_pixel(px, py).0,
        [0, 0, 0, 255],
        "the conifer floor is slot 0"
    );
    // the other tiles have no tarmac in their palette
    for tile in ["001-000", "000-001", "003-003"] {
        assert!(!rvmat(&set, tile).contains("en_tarmac_old"), "{tile}");
    }
}

#[test]
fn a_tarmac_cell_shows_the_tarmac_colour_on_the_satellite_image() {
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &with_tarmac(),
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    let sat = image::load_from_memory(file(&set.files, "data/layers/s_000_000_lco.png"))
        .unwrap()
        .to_rgb8();
    let (px, py) = pixel_in(1024.0, (0, 0), 176.0, 944.0);
    let [r, g, b] = sat.get_pixel(px, py).0;
    // light baked shading is 70 to 100 % of the class colour
    for (got, class) in [r, g, b].into_iter().zip(SurfaceClass::Tarmac.rgb()) {
        assert!(
            f32::from(got) >= f32::from(class) * 0.7 - 1.0 && got <= class,
            "{got} against {class}"
        );
    }
}

/// A 1024 m map of 64 cells of 16 m, every cell with an edge of `edge_m`.
fn soft_ground(edge_m: f64, f: impl Fn(u32, u32) -> SurfaceClass + Sync) -> SurfaceGrid {
    let mut grid = SurfaceGrid::from_fn(64, 16.0, f);
    grid.fill_edge(naves_core::surface::edge_units(edge_m));
    grid
}

fn soft_layers(grid: &SurfaceGrid) -> naves_export::layers::LayerSet {
    build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        grid,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap()
}

fn mask_of(set: &naves_export::layers::LayerSet, (tx, ty): (u32, u32)) -> image::RgbaImage {
    image::load_from_memory(file(
        &set.files,
        &format!("data/layers/m_{tx:03}_{ty:03}_lca.png"),
    ))
    .unwrap()
    .to_rgba8()
}

#[test]
fn overlap_pixels_agree_in_neighbouring_tiles() {
    // A border across the seams between the tile rows and columns, soft by 8 m: every pixel that two tiles write has
    // the same class in both, read back through each tile's own palette.
    let map_m = 1024.0;
    let ground = soft_ground(8.0, |_, row| {
        if row < 32 {
            SurfaceClass::Grass
        } else {
            SurfaceClass::Meadow
        }
    });
    let set = soft_layers(&ground);
    let g = tile_grid(map_m, 32);
    let mut seen: BTreeMap<(i64, i64), (SurfaceClass, (u32, u32))> = BTreeMap::new();
    let mut shared_mixed = 0;
    for ty in 0..g.tiles_y {
        for tx in 0..g.tiles_x {
            let tile = (tx, ty);
            let counts = (0..g.tile_px)
                .flat_map(|py| (0..g.tile_px).map(move |px| (px, py)))
                .fold(BTreeMap::new(), |mut all, (px, py)| {
                    let class = class_under(&ground, &g, map_m, global_pixel(&g, tile, px, py));
                    *all.entry(class).or_insert(0_u32) += 1;
                    all
                });
            let (palette, _) = tile_palette(&counts, &BTreeMap::new(), 0);
            let mask = mask_of(&set, tile);
            for py in 0..g.tile_px {
                for px in 0..g.tile_px {
                    let slot = (0..4)
                        .find(|s| mask_colour(*s) == mask.get_pixel(px, py).0)
                        .unwrap();
                    let class = palette.slots[slot].unwrap();
                    let at = global_pixel(&g, tile, px, py);
                    if let Some((other, other_tile)) = seen.insert(at, (class, tile)) {
                        assert_eq!(
                            class, other,
                            "pixel {at:?} differs between tiles {tile:?} and {other_tile:?}"
                        );
                        shared_mixed += usize::from(class != class_under(&ground, &g, map_m, at));
                    }
                }
            }
        }
    }
    assert!(shared_mixed > 0, "no overlap pixel lies in a band");
}

#[test]
fn class_from_beyond_the_tile_uses_nearest_slot() {
    // Tile (0, 0) is soil with a grass strip at its east edge; meadow starts just outside its overlap. Its band
    // pixels draw meadow, which the tile has no slot for: they take the slot of grass, the class meadow is nearest to,
    // never slot 0 (soil).
    let ground = soft_ground(31.875, |col, _| match col {
        0..=11 => SurfaceClass::Soil,
        12..=16 => SurfaceClass::Grass,
        _ => SurfaceClass::Meadow,
    });
    let set = soft_layers(&ground);
    let mask = mask_of(&set, (0, 0));
    let mut meadow_seen = false;
    for py in 100..400 {
        for px in 496..512 {
            let colour = mask.get_pixel(px, py).0;
            assert_eq!(colour, mask_colour(1), "pixel ({px}, {py}) is not grass");
            meadow_seen = true;
        }
    }
    assert!(meadow_seen);
}

#[test]
fn soft_build_is_reproducible() {
    let ground = soft_ground(8.0, |col, row| {
        if (col + row) % 7 < 3 {
            SurfaceClass::Rock
        } else {
            SurfaceClass::Grass
        }
    });
    assert_eq!(soft_layers(&ground), soft_layers(&ground));
}

#[test]
fn satellite_mixes_class_colours_in_band() {
    let ground = soft_ground(16.0, |col, _| {
        if col < 32 {
            SurfaceClass::Grass
        } else {
            SurfaceClass::Rock
        }
    });
    let set = soft_layers(&ground);
    let sat = |tile: &str| {
        image::load_from_memory(file(&set.files, &format!("data/layers/s_{tile}_lco.png")))
            .unwrap()
            .to_rgb8()
    };
    let west = sat("001_001");
    let east = sat("002_001");
    // flat ground: far from the border every pixel of a class has the same shaded colour
    let grass = west.get_pixel(100, 200).0;
    let rock = east.get_pixel(400, 200).0;
    assert_ne!(grass, rock);
    let mut between = 0;
    for image in [&west, &east] {
        for pixel in image.pixels() {
            for c in 0..3 {
                let (lo, hi) = (grass[c].min(rock[c]), grass[c].max(rock[c]));
                assert!(
                    (lo.saturating_sub(1)..=hi.saturating_add(1)).contains(&pixel.0[c]),
                    "channel {c} of {:?} is outside {grass:?}..{rock:?}",
                    pixel.0
                );
            }
            between += usize::from(pixel.0 != grass && pixel.0 != rock);
        }
    }
    assert!(between > 0, "no pixel mixes the two colours");
}

// ---- ground edits and the palette ----

/// Five classes on a tile, the meadow the rarest.
fn five_counts() -> BTreeMap<SurfaceClass, u32> {
    BTreeMap::from([
        (SurfaceClass::Grass, 900),
        (SurfaceClass::Rock, 800),
        (SurfaceClass::Soil, 700),
        (SurfaceClass::ForestConifer, 600),
        (SurfaceClass::Meadow, 10),
    ])
}

#[test]
fn edited_class_takes_a_slot() {
    let edited = BTreeMap::from([(SurfaceClass::Meadow, 10)]);
    let (palette, merged) = tile_palette(&five_counts(), &edited, 5);
    assert_eq!(palette.slots[0], Some(SurfaceClass::Meadow));
    assert_eq!(palette.slots[1], Some(SurfaceClass::Grass));
    // the forest floor is the rarest of the others now and is the one that is merged
    assert!(!merged.contains_key(&SurfaceClass::Meadow));
    assert!(
        merged.contains_key(&SurfaceClass::ForestConifer),
        "{merged:?}"
    );
}

#[test]
fn leftover_class_merges_into_the_dominant_class_not_slot_zero() {
    // slot 0 is the edited meadow (10 pixels); the forest floor has no nearest class in the palette and is drawn
    // as the most frequent class of the tile, grass, not as the edited meadow
    let edited = BTreeMap::from([(SurfaceClass::Meadow, 10)]);
    let (palette, merged) = tile_palette(&five_counts(), &edited, 5);
    assert_eq!(palette.slots[0], Some(SurfaceClass::Meadow));
    assert_eq!(
        merged.get(&SurfaceClass::ForestConifer),
        Some(&SurfaceClass::Grass)
    );
}

#[test]
fn four_edited_classes_leave_the_background_the_most_frequent_palette_class() {
    // grass (9000 pixels) loses its slot to four edited classes; it is drawn as the most frequent of them
    let counts = BTreeMap::from([
        (SurfaceClass::Grass, 9000),
        (SurfaceClass::Meadow, 30),
        (SurfaceClass::Rock, 40),
        (SurfaceClass::Soil, 700),
        (SurfaceClass::Sand, 10),
    ]);
    let edited = BTreeMap::from([
        (SurfaceClass::Meadow, 30),
        (SurfaceClass::Rock, 40),
        (SurfaceClass::Soil, 20),
        (SurfaceClass::Sand, 10),
    ]);
    let (palette, merged) = tile_palette(&counts, &edited, 5);
    // slot 0 is the rock (most edited pixels), the fallback is the soil (most pixels)
    assert_eq!(palette.slots[0], Some(SurfaceClass::Rock));
    assert!(!palette.slots.contains(&Some(SurfaceClass::Grass)));
    assert_eq!(merged.get(&SurfaceClass::Grass), Some(&SurfaceClass::Soil));
}

#[test]
fn small_edit_does_not_take_a_slot() {
    let edited = BTreeMap::from([(SurfaceClass::Meadow, 1)]);
    let with = tile_palette(&five_counts(), &edited, 5);
    let without = tile_palette(&five_counts(), &BTreeMap::new(), 0);
    assert_eq!(with, without);
    assert!(with.1.contains_key(&SurfaceClass::Meadow));
}

#[test]
fn no_edits_same_palette_as_before() {
    let counts = BTreeMap::from([
        (SurfaceClass::Soil, 500),
        (SurfaceClass::Grass, 900),
        (SurfaceClass::Rock, 300),
    ]);
    let (palette, _) = tile_palette(&counts, &BTreeMap::new(), 7);
    assert_eq!(
        palette.slots,
        [
            Some(SurfaceClass::Grass),
            Some(SurfaceClass::Soil),
            Some(SurfaceClass::Rock),
            None,
        ]
    );
}

#[test]
fn five_edited_classes_report() {
    // five classes in every tile, all of them painted by edits: one of them has no slot and is reported
    let class = |row: u32| match row % 16 {
        0..=2 => SurfaceClass::Rock,
        3..=5 => SurfaceClass::Grass,
        6..=8 => SurfaceClass::ForestConifer,
        9..=11 => SurfaceClass::Soil,
        _ => SurfaceClass::Meadow,
    };
    let mut grid = SurfaceGrid::from_fn(64, 16.0, |_, row| class(row));
    for index in 0..64 * 64 {
        grid.mark_edited(index);
    }
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &grid,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    assert_eq!(set.edit_merged.len(), 16, "{:?}", set.edit_merged);
    assert!(
        set.edit_merged
            .iter()
            .all(|(_, classes)| classes.len() == 1)
    );
    // the same ground without edits reports nothing
    let plain = SurfaceGrid::from_fn(64, 16.0, |_, row| class(row));
    let set = build_layers(
        &flat(256, 100.0),
        32,
        PREFIX,
        &plain,
        &Materials::TEMPERATE,
        None,
    )
    .unwrap();
    assert_eq!(set.edit_merged.len(), 0);
}

#[test]
fn the_rock_under_water_has_a_slot_on_every_tile_it_is_seen_on() {
    // a river of one cell of rock in every tile among four classes that are all more frequent; without a slot the rock
    // is drawn as the most frequent of them, with its plants in the water
    let class = |row: u32| match row % 16 {
        0 => SurfaceClass::Rock,
        1..=3 => SurfaceClass::Soil,
        4..=6 => SurfaceClass::Grass,
        7..=10 => SurfaceClass::Meadow,
        _ => SurfaceClass::ForestConifer,
    };
    let rocky = |wet: bool| {
        let mut grid = SurfaceGrid::from_fn(64, 16.0, |_, row| class(row));
        for index in (0..64 * 64).filter(|i| wet && (i / 64) % 16 == 0) {
            grid.mark_under_water(index);
        }
        let set = build_layers(
            &flat(256, 100.0),
            32,
            PREFIX,
            &grid,
            &Materials::TEMPERATE,
            None,
        )
        .unwrap();
        assert_eq!(set.edit_merged.len(), 0);
        set.merged.get(&SurfaceClass::Rock).copied().unwrap_or(0)
    };
    assert!(rocky(false) > 0);
    assert_eq!(rocky(true), 0);
}
