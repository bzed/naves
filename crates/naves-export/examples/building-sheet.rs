// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes the contact sheet of the building models of the installed DayZ Server: every model of the catalogue from
//! above, with its entrances and its tags, to check `data/buildings.toml` by eye. It shows shapes of the game: keep
//! it on your machine, for example under `target/`.
//!
//! With the program `dayzmake` (3.4 or newer) and the DayZ client it also has two pictures of each model, in the
//! folder `pictures` beside the page, and the size of the visible mesh. The first run takes some minutes. Pictures
//! that exist are kept: delete the folder after an update of the game.
//!
//! `cargo run --release -p naves-export --example building-sheet <out.html>`

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a developer tool; it talks to its user"
)]

use std::collections::BTreeMap;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use naves_export::building_catalog::shape::meshes;
use naves_export::building_catalog::{BuildingCatalog, parse_tags};
use naves_export::building_sheet::{Entry, page};
use naves_export::game_files::GameFiles;
use naves_export::tools::Tools;
use rayon::prelude::*;
use wait_timeout::ChildExt as _;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Folder of the pictures, beside the page.
const PICTURES: &str = "pictures";
/// The sides that are shown: the name and the turn of the camera in degrees.
const SIDES: [(&str, &str); 2] = [("front", "0"), ("back", "180")];
/// How many pictures are made at once.
const AT_ONCE: usize = 4;
/// One call of `dayzmake` may take this long; the first one may have to make its index.
const TIMEOUT: Duration = Duration::from_secs(300);

/// Runs `dayzmake` and gives what it prints.
fn dayzmake(args: &[&str]) -> Result<Vec<u8>> {
    // files and not pipes, so that a long answer cannot block it
    let (mut out, mut err) = (tempfile::tempfile()?, tempfile::tempfile()?);
    let mut child = Command::new("dayzmake")
        .args(args)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?)
        .spawn()
        .map_err(|why| format!("cannot run dayzmake: {why}"))?;
    let Some(status) = child.wait_timeout(TIMEOUT)? else {
        child.kill()?;
        child.wait()?;
        return Err(format!("dayzmake {} took too long", args.join(" ")).into());
    };
    if !status.success() {
        let mut why = String::new();
        err.rewind()?;
        err.read_to_string(&mut why)?;
        return Err(format!("dayzmake {}: {status}: {}", args.join(" "), why.trim()).into());
    }
    let mut bytes = Vec::new();
    out.rewind()?;
    out.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Width, height and length of the visible mesh of the models below `structures`, by path in lower case.
fn sizes() -> Result<BTreeMap<String, [f64; 3]>> {
    let found = dayzmake(&[
        "model",
        "find",
        "--json",
        "--all",
        "--max",
        "1000000",
        "--regex",
        "structures",
    ])?;
    let found: serde_json::Value = serde_json::from_slice(&found)?;
    let results = found.get("results").and_then(|r| r.as_array());
    let results = results.ok_or("dayzmake model find gave no results")?;
    let mut sizes = BTreeMap::new();
    for result in results {
        let axis = |name: &str| result.get("size")?.get(name)?.as_f64();
        let model = result.get("model").and_then(|m| m.as_str());
        if let (Some(model), Some(x), Some(y), Some(z)) = (model, axis("x"), axis("y"), axis("z")) {
            let path = model.to_ascii_lowercase().replace('/', r"\");
            sizes.entry(path).or_insert([x, y, z]);
        }
    }
    Ok(sizes)
}

/// The picture of one side of the model at `path` in `folder`, as path from the page; it is made if it is not there.
fn picture(path: &str, folder: &Path, (side, turn): (&str, &str)) -> Result<String> {
    let stem = path.strip_suffix(".p3d").unwrap_or(path);
    let name: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let file = format!("{name}-{side}.png");
    let target = folder.join(&file);
    if !target.is_file() {
        // under its name only when it is whole
        let scratch = tempfile::tempdir_in(folder)?;
        let part = scratch.path().join("part.png");
        let part_name = part.to_str().ok_or("the folder is not UTF-8")?;
        dayzmake(&[
            "model", "render", "--view", "angled", "--turn", turn, "--size", "400", path, part_name,
        ])?;
        std::fs::rename(&part, &target)?;
    }
    Ok(format!("{PICTURES}/{file}"))
}

/// Adds the pictures and the sizes, and says what is missing.
fn illustrate(entries: &mut [Entry], folder: &Path) -> Result<Vec<String>> {
    let sizes = match sizes() {
        Ok(sizes) => sizes,
        Err(why) => {
            return Ok(vec![format!(
                "No pictures and no sizes of the visible meshes; they need the program dayzmake and the DayZ client: {why}"
            )]);
        }
    };
    std::fs::create_dir_all(folder)?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(AT_ONCE)
        .build()?;
    let failed: Vec<String> = pool.install(|| {
        entries
            .par_iter_mut()
            .flat_map_iter(|entry| {
                let path = &entry.model.path;
                entry.size = sizes.get(path).copied();
                let mut failed = Vec::new();
                for side in SIDES {
                    match picture(path, folder, side) {
                        Ok(picture) => entry.pictures.push(picture),
                        Err(why) => {
                            failed.push(format!("No picture of the {} of {path}: {why}", side.0));
                        }
                    }
                }
                failed
            })
            .collect()
    });
    match &failed[..] {
        // most likely one reason for all
        [first, ..] if entries.iter().all(|entry| entry.pictures.is_empty()) => Ok(vec![format!(
            "All {} pictures of the {} models are missing. The first: {first}",
            failed.len(),
            entries.len()
        )]),
        _ => Ok(failed),
    }
}

fn main() -> Result<()> {
    let Some(out) = std::env::args().nth(1) else {
        return Err("usage: building-sheet <out.html>".into());
    };
    let tools = Tools::locate()?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let tags = parse_tags(include_str!("../data/buildings.toml"))?;
    let (files, _) = GameFiles::open(&tools.dayz_server, &[])?;
    let paths: Vec<&str> = catalog.models().iter().map(|m| m.path.as_str()).collect();
    let mut entries = Vec::with_capacity(paths.len());
    for (model, (path, bytes)) in catalog.models().iter().zip(files.read_many(&paths)) {
        let read = meshes(&bytes?).map_err(|why| format!("{path}: {why}"))?;
        entries.push(Entry {
            model: model.clone(),
            meshes: read.ok_or_else(|| format!("{path} has no collision mesh"))?,
            pictures: Vec::new(),
            size: None,
        });
    }
    let folder = Path::new(&out).parent().unwrap_or(Path::new(""));
    let folder = std::path::absolute(folder.join(PICTURES))?;
    let notes = illustrate(&mut entries, &folder)?;
    for note in &notes {
        eprintln!("{note}");
    }
    let above = folder.parent().ok_or("the page needs a folder")?;
    std::fs::create_dir_all(above)?;
    // the old page stays until the new one is whole
    let mut new = tempfile::NamedTempFile::new_in(above)?;
    new.write_all(page(&entries, &tags, &notes, catalog.warnings()).as_bytes())?;
    new.persist(&out)?;
    println!("{} models: {out}", entries.len());
    Ok(())
}
