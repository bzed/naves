// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Prints how far the plants of a built world stand above (positive) or below the ground: for every plant model
//! the count and the 5th, 50th and 95th percentile of the height of the model's origin less the terrain below it. It
//! reads the world the build staged for `binarize`, and the models from the game's server install (they are
//! unpacked to a temporary folder; `TMPDIR` says where).
//!
//! `cargo run --release -p naves-export --example ground-levels <build dir>`

#![expect(
    clippy::print_stdout,
    clippy::indexing_slicing,
    reason = "a developer tool; it talks to its user, and its indices are in fixed arrays and filled maps"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use naves_core::heightmap::Heightmap;
use naves_export::plant_library::{library_model, write_library};
use naves_export::staged_models::{bounding_centre, model_file};
use naves_export::tools::Tools;
use naves_export::tree_catalog::unpack_plants;
use naves_formats::wrp8::EditableWorld;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The staged world of `build`: the one `.wrp` below `staging/P/naves/worlds`.
fn staged_world(build: &str) -> Result<PathBuf> {
    let worlds = PathBuf::from(build).join("staging/P/naves/worlds");
    for world in std::fs::read_dir(&worlds)? {
        let world = world?;
        let wrp = world.path().join(world.file_name()).with_extension("wrp");
        if wrp.is_file() {
            return Ok(wrp);
        }
    }
    Err(format!("no staged world below {}", worlds.display()).into())
}

fn main() -> Result<()> {
    let build = std::env::args()
        .nth(1)
        .ok_or("usage: ground-levels <build dir>")?;
    let bytes = std::fs::read(staged_world(&build)?)?;
    let world = EditableWorld::read(&mut bytes.as_slice())?;
    #[expect(clippy::cast_precision_loss, reason = "grid sizes")]
    let cell_m = world.cell_size * world.land_range_x as f32 / world.terrain_range_x as f32;
    let ground = Heightmap {
        size: world.terrain_range_x,
        cell_m,
        h: world.elevation,
    };
    let plants: Vec<_> = world
        .objects
        .iter()
        .filter(|o| {
            let model = o.model.to_ascii_lowercase().replace('/', "\\");
            model.starts_with("dz\\plants") || library_model(&model).is_some()
        })
        .collect();
    let mut models: Vec<&str> = plants.iter().map(|o| o.model.as_str()).collect();
    models.sort_unstable();
    models.dedup();
    let drive = tempfile::tempdir()?;
    unpack_plants(&Tools::locate()?.dayz_server, &models, drive.path())?;
    write_library(&drive.path().join("naves/plants"))?;
    let mut centres = BTreeMap::new();
    for model in models {
        let file = model_file(drive.path(), model).ok_or_else(|| format!("no {model}"))?;
        centres.insert(model, bounding_centre(&std::fs::read(file)?)?);
    }

    let mut heights: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for object in &plants {
        let t = object.transform;
        let centre = centres[object.model.as_str()];
        // the origin is at position - M * centre; M is stored column by column
        let origin: [f32; 3] = std::array::from_fn(|row| {
            t[9 + row]
                - (0..3)
                    .map(|axis| t[3 * axis + row] * centre[axis])
                    .sum::<f32>()
        });
        let below = ground.sample_game(f64::from(origin[0]), f64::from(origin[2]));
        heights
            .entry(&object.model)
            .or_default()
            .push(f64::from(origin[1]) - below);
    }
    println!(
        "{:>8} {:>7} {:>7} {:>7}  model",
        "count", "5 %", "50 %", "95 %"
    );
    for (model, mut found) in heights {
        found.sort_unstable_by(f64::total_cmp);
        let at = |percent: usize| found[(found.len() - 1) * percent / 100];
        println!(
            "{:>8} {:>7.2} {:>7.2} {:>7.2}  {model}",
            found.len(),
            at(5),
            at(50),
            at(95)
        );
    }
    Ok(())
}
