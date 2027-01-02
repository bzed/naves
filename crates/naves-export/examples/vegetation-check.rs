// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Measures the forest of a mountain map (mountain forest design, *Measures*): it runs the build's whole pipeline on a
//! project, without packing anything, and prints the figures of the design's table, the trees per hectare of
//! woodland by slope, and the share of the ground by 100 m of real height, from the data and as built.
//!
//! `cargo run --release -p naves-export --example vegetation-check <project dir> [--line x,y x,y]`
//!
//! With `--line` it also lists the plants within [`BESIDE_LINE_M`] of a line on the map (map metres) by 100 m of it: the
//! fill that placed them, what they are and the ground that OpenStreetMap draws there.
//!
//! The figures are counted here, from the plants and the ground of the finished map, not taken from the code that
//! places them: what a crest or a steep cell is, is written down a second time on purpose. It needs the project's data
//! and the DayZ tools. The project is built from, never written to by this tool; work on a copy all the same.

#![expect(
    clippy::print_stdout,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::struct_excessive_bools,
    reason = "a developer tool; it talks to its user, and its indices are clamped to its own grids"
)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::Instant;

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::PlacedObject;
use naves_core::project::Project;
use naves_core::surface::{
    LoadedSources, SurfaceClass, SurfaceGrid, SurfaceSources, build_surfaces,
};
use naves_core::vegetation::fills::split_fill_id;
use naves_core::vegetation::tags::{Kind, TreeTags, project_tags};
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::layers::{build_layers, climate_materials};
use naves_export::tools::Tools;
use rayon::prelude::*;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type At = (f64, f64);

const USAGE: &str = "usage: vegetation-check <project dir> [--line x,y x,y]";
/// The side of a cell of the grid that the ground is counted on (map metres).
const STEP_M: f64 = 4.0;
/// Ground this near to a mountain pine is part of its thicket (map metres).
const THICKET_REACH_M: f64 = 3.0;
/// How far from the line of `--line` a plant is listed (map metres).
const BESIDE_LINE_M: f64 = 60.0;
/// The limits of the classes of slope of the woodland table (degrees).
const SLOPES: [f64; 9] = [0.0, 15.0, 25.0, 35.0, 40.0, 45.0, 50.0, 60.0, 90.0];

/// What the map says of every cell of the counting grid.
struct Ground {
    side: usize,
    cells: Vec<Cell>,
}

#[derive(Clone, Copy)]
struct Cell {
    /// Real metres.
    height: f64,
    slope: f64,
    drawn: SurfaceClass,
    /// The land cover calls it trees.
    wooded: bool,
    /// Scrub of OpenStreetMap or the land cover.
    scrub: bool,
    built: SurfaceClass,
    /// More than 10 m real above the mean of its surroundings.
    crest: bool,
    /// Steeper than 50 degrees over 12 m, by the slope of the ground as built.
    cliff: bool,
}

/// A plant as built.
struct Plant<'a> {
    at: At,
    /// What the map says of its very place.
    here: Cell,
    fill: &'a str,
    tags: Option<&'a TreeTags>,
}

impl Plant<'_> {
    fn is_tree(&self) -> bool {
        self.tags.is_some_and(|t| t.kind == Kind::Tree)
    }

    /// The belt's own bush, or any plant of its fills but the single trees of its lowest part.
    fn is_pine(&self) -> bool {
        self.tags.is_some_and(|t| t.species == "pinusmugo")
            || (self.fill.starts_with("dwarf_pine/") && !self.fill.starts_with("dwarf_pine/tree"))
    }
}

/// The heights' mean over a square of `2 * reach_m` a side around every vertex, by sums over rectangles.
struct Means {
    side: usize,
    cell_m: f64,
    sums: Vec<f64>,
    reach: usize,
}

impl Means {
    fn new(hm: &Heightmap, reach_m: f64) -> Means {
        let side = hm.size as usize;
        let mut sums = vec![0.0; (side + 1) * (side + 1)];
        for row in 0..side {
            let mut line = 0.0;
            for col in 0..side {
                line += f64::from(hm.h[row * side + col]);
                sums[(row + 1) * (side + 1) + col + 1] = sums[row * (side + 1) + col + 1] + line;
            }
        }
        Means {
            side,
            cell_m: f64::from(hm.cell_m),
            sums,
            reach: (reach_m / f64::from(hm.cell_m)).round() as usize,
        }
    }

    /// The mean around `at`, between those of the four vertices around it.
    fn at(&self, at: At) -> f64 {
        let (x, y) = (at.0 / self.cell_m, at.1 / self.cell_m);
        let (x0, y0) = (x.floor().max(0.0), y.floor().max(0.0));
        let (fx, fy) = ((x - x0).clamp(0.0, 1.0), (y - y0).clamp(0.0, 1.0));
        let (c, r) = (x0 as usize, y0 as usize);
        let south = self.around(c, r) * (1.0 - fx) + self.around(c + 1, r) * fx;
        let north = self.around(c, r + 1) * (1.0 - fx) + self.around(c + 1, r + 1) * fx;
        south * (1.0 - fy) + north * fy
    }

    fn around(&self, col: usize, row: usize) -> f64 {
        let range = |i: usize| {
            let i = i.min(self.side - 1);
            (
                i.saturating_sub(self.reach),
                (i + self.reach + 1).min(self.side),
            )
        };
        let ((c0, c1), (r0, r1)) = (range(col), range(row));
        let sum = |r: usize, c: usize| self.sums[r * (self.side + 1) + c];
        (sum(r1, c1) - sum(r0, c1) - sum(r1, c0) + sum(r0, c0)) / ((r1 - r0) * (c1 - c0)) as f64
    }
}

fn steep_deg(hm: &Heightmap, at: At, reach_m: f64) -> f64 {
    let h = |dx: f64, dy: f64| f64::from(hm.sample(at.0 + dx, at.1 + dy).height);
    let x = (h(reach_m, 0.0) - h(-reach_m, 0.0)) / (2.0 * reach_m);
    let y = (h(0.0, reach_m) - h(0.0, -reach_m)) / (2.0 * reach_m);
    x.hypot(y).atan().to_degrees()
}

/// The cells of the counting grid, and the same for every one of `places`.
fn ground_of(
    dir: &Path,
    project: &Project,
    out: &Generated,
    places: &[At],
) -> Result<(Ground, Vec<Cell>)> {
    let sources = LoadedSources::open(project, dir, &|_| {})?;
    // the class that OpenStreetMap draws, grass where it draws none: decided on a level map, without the land cover
    let level = Heightmap {
        h: vec![0.0; out.heightmap.h.len()],
        ..out.heightmap.clone()
    };
    let only = SurfaceSources {
        land_cover: None,
        ..sources.as_sources()
    };
    let drawn: SurfaceGrid = build_surfaces(project, &level, &only)?.grid;
    // ... and with the land cover, whose shrubs are drawn scrub too
    let decided: SurfaceGrid = build_surfaces(project, &level, &sources.as_sources())?.grid;
    let hm = &out.heightmap;
    let map_m = f64::from(hm.size) * f64::from(hm.cell_m);
    let side = (map_m / STEP_M) as usize;
    let real = project.scale.height;
    let means = Means::new(hm, 120.0 * project.scale.horizontal);
    // the ground has a class per cell of its own grid
    let size_m = out.surfaces.cell_m;
    let middle = |v: f64| ((v / size_m).floor() + 0.5) * size_m;
    let cell_centre = |at: At| (middle(at.0), middle(at.1));
    let cell_at = |frame: Option<&MapGeo>, at: At| {
        let sample = hm.sample(at.0, at.1);
        let code = frame
            .and_then(|f| f.to_geo(at.0, at.1).ok())
            .and_then(|(lat, lon)| sources.land_cover.as_ref()?.class_code(lat, lon))
            .unwrap_or(0);
        let height = f64::from(sample.height);
        Cell {
            height: height / real,
            slope: f64::from(sample.slope_deg()),
            drawn: drawn.at(at.0, at.1),
            wooded: matches!(code, 10 | 95),
            scrub: decided.at(at.0, at.1) == SurfaceClass::Scrub,
            built: out.surfaces.at(at.0, at.1),
            crest: (height - means.at(at)) / real > 10.0,
            cliff: steep_deg(hm, cell_centre(at), 6.0) > 50.0,
        }
    };
    let frame = || MapGeo::new(project).ok();
    let cells = (0..side * side)
        .into_par_iter()
        .map_init(frame, |frame, i| {
            let at = |i: usize| (i as f64 + 0.5) * STEP_M;
            cell_at(frame.as_ref(), (at(i % side), at(i / side)))
        })
        .collect();
    let exact = places
        .par_iter()
        .map_init(frame, |frame, &at| cell_at(frame.as_ref(), at))
        .collect();
    Ok((Ground { side, cells }, exact))
}

/// Whether a mountain pine stands near, per cell of 1 m.
struct Thickets {
    side: usize,
    near: Vec<bool>,
}

impl Thickets {
    fn new(plants: &[Plant<'_>], map_m: f64) -> Thickets {
        let side = map_m as usize;
        let mut near = vec![false; side * side];
        let reach = THICKET_REACH_M as isize;
        for plant in plants.iter().filter(|p| p.is_pine()) {
            let (x, y) = (plant.at.0 as isize, plant.at.1 as isize);
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let (cx, cy) = (x + dx, y + dy);
                    if dx * dx + dy * dy <= reach * reach
                        && cx >= 0
                        && cy >= 0
                        && (cx as usize) < side
                        && (cy as usize) < side
                    {
                        near[cy as usize * side + cx as usize] = true;
                    }
                }
            }
        }
        Thickets { side, near }
    }

    fn at(&self, at: At) -> bool {
        let index = |v: f64| (v.max(0.0) as usize).min(self.side - 1);
        self.near[index(at.1) * self.side + index(at.0)]
    }
}

fn percent(part: usize, whole: usize) -> f64 {
    100.0 * part as f64 / whole.max(1) as f64
}

fn is_wood(class: SurfaceClass) -> bool {
    matches!(
        class,
        SurfaceClass::ForestConifer | SurfaceClass::ForestDeciduous
    )
}

/// The ground classes that design 4 turns to rock on a cliff.
fn is_soft(class: SurfaceClass) -> bool {
    is_wood(class)
        || matches!(
            class,
            SurfaceClass::Grass | SurfaceClass::Meadow | SurfaceClass::Scrub
        )
}

fn print_figures(line: f64, plants: &[Plant<'_>], ground: &Ground, near: &Thickets) {
    let count =
        |f: &dyn Fn(&Plant<'_>, &Cell) -> bool| plants.iter().filter(|p| f(p, &p.here)).count();
    let (mut scrub, mut pine, mut soft) = (0, 0, 0);
    for (i, cell) in ground.cells.iter().enumerate() {
        let at = (
            ((i % ground.side) as f64 + 0.5) * STEP_M,
            ((i / ground.side) as f64 + 0.5) * STEP_M,
        );
        // (the lowest 100 m mix with the ordinary scrub)
        if cell.scrub && is_soft_or_rock(cell.built) && cell.height > line - 400.0 {
            scrub += 1;
            pine += usize::from(near.at(at));
        }
        soft += usize::from(cell.cliff && is_soft(cell.built));
    }
    println!("plants: {}", plants.len());
    println!(
        "plants between 2000 and 2300 m real: {}",
        count(&|_, c| c.height >= 2000.0 && c.height < 2300.0)
    );
    println!(
        "plants above the tree line: {}, of them trees {}",
        count(&|_, c| c.height >= line),
        count(&|p, c| p.is_tree() && c.height >= line)
    );
    println!(
        "drawn scrub from 400 m below the line up that is pine thicket: {:.1} % of {:.1} ha",
        percent(pine, scrub),
        scrub as f64 * STEP_M * STEP_M / 10_000.0
    );
    println!(
        "pines on crests without drawn scrub: {}",
        count(&|p, c| p.is_pine() && c.crest && !c.scrub)
    );
    for size in 1..=3 {
        let here = |p: &Plant<'_>, c: &Cell| {
            p.is_tree()
                && p.tags.is_some_and(|t| t.size == size)
                && c.drawn == SurfaceClass::Rock
                && c.height >= line - 300.0
        };
        let mut by_fill: BTreeMap<&str, usize> = BTreeMap::new();
        for p in plants.iter().filter(|p| here(p, &p.here)) {
            *by_fill.entry(base_of(p.fill)).or_default() += 1;
        }
        println!("trees of size {size} on drawn rock from 300 m below the line up: {by_fill:?}");
    }
    println!(
        "forest, grass, meadow or scrub above 50 degrees: {soft} cells of {STEP_M} m ({:.1} ha)",
        soft as f64 * STEP_M * STEP_M / 10_000.0
    );
}

/// Whether plants can stand on the ground as built: no road, water or settlement.
fn is_soft_or_rock(class: SurfaceClass) -> bool {
    is_soft(class) || class == SurfaceClass::Rock
}

fn base_of(fill: &str) -> &str {
    if fill.starts_with("dwarf_pine/") {
        return fill;
    }
    fill.split('/').next().unwrap_or(fill)
}

fn print_slopes(plants: &[Plant<'_>], ground: &Ground) {
    println!("\nwoodland of the land cover by slope");
    println!(
        "{:>10} {:>8} {:>10} {:>12}",
        "degrees", "km2", "trees/ha", "size 3 /ha"
    );
    for pair in SLOPES.windows(2) {
        let (low, high) = (pair[0], pair[1]);
        let here = |c: &Cell| c.wooded && c.slope >= low && c.slope < high;
        let ha = ground.cells.iter().filter(|c| here(c)).count() as f64 * STEP_M * STEP_M / 1.0e4;
        let trees = |least: u8| {
            plants
                .iter()
                .filter(|p| p.is_tree() && p.tags.is_some_and(|t| t.size >= least) && here(&p.here))
                .count() as f64
        };
        println!(
            "{:>10} {:>8.2} {:>10.0} {:>12.1}",
            format!("{low:.0}-{high:.0}"),
            ha / 100.0,
            trees(0) / ha.max(1.0e-9),
            trees(3) / ha.max(1.0e-9)
        );
    }
}

fn print_heights(plants: &[Plant<'_>], ground: &Ground, near: &Thickets) {
    println!(
        "\nshare of the ground by real height: in the data, then as built (pine: ground in a thicket; crest: of the ground)"
    );
    println!(
        "{:>6} {:>8} | {:>5} {:>6} {:>6} {:>5} | {:>6} {:>5} {:>5} {:>5} {:>5} {:>5} {:>5} | {:>8} {:>8} {:>8}",
        "from m",
        "ha",
        "wood",
        "trees",
        "scrub",
        "rock",
        "forest",
        "scrub",
        "grass",
        "rock",
        "snow",
        "pine",
        "crest",
        "trees/ha",
        "pines/ha",
        "other/ha"
    );
    let band = |height: f64| (height / 100.0).floor() as i64;
    let mut counts: BTreeMap<i64, [usize; 12]> = BTreeMap::new();
    for (i, c) in ground.cells.iter().enumerate() {
        let at = (
            ((i % ground.side) as f64 + 0.5) * STEP_M,
            ((i / ground.side) as f64 + 0.5) * STEP_M,
        );
        let facts = [
            true,
            is_wood(c.drawn),
            c.wooded,
            c.drawn == SurfaceClass::Scrub,
            c.drawn == SurfaceClass::Rock,
            is_wood(c.built),
            c.built == SurfaceClass::Scrub,
            matches!(c.built, SurfaceClass::Grass | SurfaceClass::Meadow),
            c.built == SurfaceClass::Rock,
            c.built == SurfaceClass::Snow,
            near.at(at),
            c.crest,
        ];
        for (n, fact) in counts
            .entry(band(c.height))
            .or_default()
            .iter_mut()
            .zip(facts)
        {
            *n += usize::from(fact);
        }
    }
    let mut stand: BTreeMap<i64, [usize; 3]> = BTreeMap::new();
    for p in plants {
        let kind = if p.is_tree() {
            0
        } else if p.is_pine() {
            1
        } else {
            2
        };
        stand.entry(band(p.here.height)).or_default()[kind] += 1;
    }
    for (height, n) in counts {
        let ha = n[0] as f64 * STEP_M * STEP_M / 1.0e4;
        let share = |i: usize| percent(n[i], n[0]);
        let plants = stand.get(&height).copied().unwrap_or_default();
        let per_ha = |i: usize| plants[i] as f64 / ha;
        println!(
            "{:>6} {:>8.1} | {:>5.1} {:>6.1} {:>6.1} {:>5.1} | {:>6.1} {:>5.1} {:>5.1} {:>5.1} {:>5.1} {:>5.1} {:>5.1} | {:>8.1} {:>8.1} {:>8.1}",
            height * 100,
            ha,
            share(1),
            share(2),
            share(3),
            share(4),
            share(5),
            share(6),
            share(7),
            share(8),
            share(9),
            share(10),
            share(11),
            per_ha(0),
            per_ha(1),
            per_ha(2),
        );
    }
}

fn print_line(plants: &[Plant<'_>], from: At, to: At) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    println!("\nplants within {BESIDE_LINE_M} m of the line, by 100 m of it");
    let mut found: BTreeMap<(i64, String), usize> = BTreeMap::new();
    for p in plants {
        let (px, py) = (p.at.0 - from.0, p.at.1 - from.1);
        let along = (px * dx + py * dy) / length;
        let aside = (px * dy - py * dx) / length;
        if along < 0.0 || along > length || aside.abs() > BESIDE_LINE_M {
            continue;
        }
        let cell = p.here;
        let what = p.tags.map_or_else(
            || "untagged".to_owned(),
            |t| format!("{:?} {} {}", t.kind, t.size, t.species),
        );
        let key = format!(
            "{:<20} {what:<28} on drawn {:?}, built {:?}{}",
            base_of(p.fill),
            cell.drawn,
            cell.built,
            if cell.wooded {
                ", trees in the land cover"
            } else {
                ""
            }
        );
        *found.entry(((along / 100.0) as i64, key)).or_default() += 1;
    }
    for ((part, what), n) in found {
        println!("{:>5} m {n:>5}  {what}", part * 100);
    }
}

fn digest(objects: &[PlacedObject], out: &Generated) -> u64 {
    let mut hasher = DefaultHasher::new();
    for (o, h) in objects.iter().zip(&out.vegetation_heights) {
        o.model.hash(&mut hasher);
        for v in [o.x, o.y, o.yaw, o.scale, f64::from(*h)] {
            v.to_bits().hash(&mut hasher);
        }
    }
    for i in 0..(out.surfaces.size as usize).pow(2) {
        out.surfaces.class_of(i).hash(&mut hasher);
    }
    hasher.finish()
}

fn place(text: Option<String>) -> Result<At> {
    let text = text.ok_or(USAGE)?;
    let (x, y) = text.split_once(',').ok_or(USAGE)?;
    Ok((x.parse()?, y.parse()?))
}

/// The line of `--line`: one with a length, so that places can be measured along it.
fn line_between(from: At, to: At) -> Result<(At, At)> {
    let length = (to.0 - from.0).hypot(to.1 - from.1);
    if length.is_finite() && length > 0.0 {
        Ok((from, to))
    } else {
        Err("the two ends of --line must be different places on the map".into())
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or(USAGE)?;
    let dir = Path::new(&dir);
    let line = match args.next().as_deref() {
        None => None,
        Some("--line") => Some(line_between(place(args.next())?, place(args.next())?)?),
        Some(_) => return Err(USAGE.into()),
    };
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let steps: RefCell<Vec<(Instant, String)>> = RefCell::default();
    let out = generate_with(dir, &project, &tools, Stages::DEFAULT, &|text| {
        steps.borrow_mut().push((Instant::now(), text.to_owned()));
    })?;
    steps.borrow_mut().push((Instant::now(), String::new()));
    let tags = project_tags(dir)?;
    let report = out.vegetation_report.as_ref().ok_or("no vegetation")?;
    let places: Vec<At> = out.vegetation.iter().map(|o| (o.x, o.y)).collect();
    let (ground, exact) = ground_of(dir, &project, &out, &places)?;
    let plants: Vec<Plant<'_>> = out
        .vegetation
        .iter()
        .zip(exact)
        .map(|(o, here)| Plant {
            at: (o.x, o.y),
            here,
            fill: o
                .id
                .as_ref()
                .and_then(|id| split_fill_id(&id.feature))
                .map_or("edited", |(fill, _)| fill),
            tags: tags.get(&o.model.to_lowercase()),
        })
        .collect();
    let near = Thickets::new(
        &plants,
        f64::from(out.heightmap.size) * f64::from(out.heightmap.cell_m),
    );

    let steps = steps.into_inner();
    for pair in steps.windows(2) {
        if [
            "Deciding where",
            "Planting",
            "Placing the big",
            "Placing the stones",
        ]
        .iter()
        .any(|name| pair[0].1.starts_with(name))
        {
            println!(
                "{:>6.1} s  {}",
                (pair[1].0 - pair[0].0).as_secs_f64(),
                pair[0].1
            );
        }
    }
    println!("digest {:016x}", digest(&out.vegetation, &out));
    println!("report: {}", serde_json::to_string(report)?);
    for warning in &out.warnings {
        println!("warning: {warning}");
    }
    let tree_line = report.tree_line_m.ok_or("no tree line")?;
    println!("tree line: {tree_line} m real");
    print_figures(tree_line, &plants, &ground, &near);
    print_slopes(&plants, &ground);
    print_heights(&plants, &ground, &near);
    if let Some((from, to)) = line {
        print_line(&plants, from, to);
    }
    let materials = climate_materials(project.climate, Some(&tools.dayz_server));
    let layers = build_layers(
        &out.heightmap,
        project.grid.land_size,
        "check",
        &out.surfaces,
        &materials.materials,
        None,
    )?;
    let merged: u64 = layers.merged.values().sum();
    println!(
        "\nmask pixels drawn as another class: {merged} ({:.3} %): {:?}",
        100.0 * merged as f64 / layers.pixels as f64,
        layers.merged
    );
    Ok(())
}
