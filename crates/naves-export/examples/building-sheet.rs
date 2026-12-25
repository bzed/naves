// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes the contact sheet of the building models of the installed DayZ Server: every model of the catalogue from
//! above, with its entrances and its tags, to check `data/buildings.toml` by eye. It shows shapes of the game: keep
//! it on your machine, for example under `target/`.
//!
//! `cargo run --release -p naves-export --example building-sheet <out.html>`

#![expect(
    clippy::print_stdout,
    reason = "a developer tool; it talks to its user"
)]

use std::path::Path;

use naves_export::building_catalog::shape::meshes;
use naves_export::building_catalog::{BuildingCatalog, parse_tags};
use naves_export::building_sheet::page;
use naves_export::game_files::GameFiles;
use naves_export::tools::Tools;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let Some(out) = std::env::args().nth(1) else {
        return Err("usage: building-sheet <out.html>".into());
    };
    let tools = Tools::locate()?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let tags = parse_tags(include_str!("../data/buildings.toml"))?;
    let (files, _) = GameFiles::open(&tools.dayz_server, &[])?;
    let paths: Vec<&str> = catalog.models().iter().map(|m| m.path.as_str()).collect();
    let mut models = Vec::with_capacity(paths.len());
    for (model, (path, bytes)) in catalog.models().iter().zip(files.read_many(&paths)) {
        let read = meshes(&bytes?).map_err(|why| format!("{path}: {why}"))?;
        let read = read.ok_or_else(|| format!("{path} has no collision mesh"))?;
        models.push((model.clone(), read));
    }
    let out = Path::new(&out);
    if let Some(folder) = out.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(out, page(&models, &tags, catalog.warnings()))?;
    println!("{} models: {}", models.len(), out.display());
    Ok(())
}
