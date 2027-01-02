// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
//
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The measurement of the pedestrian streets, the places where people walk and the paved footpaths: it builds a project
//! the way `naves build` does (without the export) and prints what the change came to.
//!
//! `cargo run -p naves-export --example streets-check -- <project dir>`
//!
//! The lines:
//!
//! - `WAY pedestrian N` and `WAY pedestrian area N`: the `highway=pedestrian` ways of the project's OpenStreetMap copy,
//!   lines and areas apart. `WAY square N paved N` counts the `place=square` of the copy and those that say they are
//!   paved.
//! - `ROAD km <family> K` per family: the kilometres of road the build laid, and `ROAD pedestrian_km K` for the
//!   stretches of them that hold a pedestrian line.
//! - `FINDING <rule> N` per rule: the findings of the build.
//! - `LOT <kind> N area_m2 A` per kind of lot, and `LOT paved N area_m2 A` over the lots that got tarmac.
//! - `STATS <json>`: every figure of the roads, as `build/report.json` has them (`roads`).
//! - `GROUND tarmac_m2 A settlement_m2 A`: the ground the build painted with tarmac and with a settlement.
//! - `WARNING <text>` for every warning of the build.
//!
//! The vegetation and the objects of the ground are switched off: they are the slow stages and change no figure here.
//! The program needs the DayZ install for the road pieces and the project's own data, like `naves build`.

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::cast_precision_loss,
    reason = "a measurement program run by hand on the example projects"
)]

use std::collections::BTreeMap;
use std::path::Path;

use naves_core::heightmap::MapGeo;
use naves_core::lot::{Paving, paving};
use naves_core::osm::ways_from;
use naves_core::osmcopy::project_copy;
use naves_core::project::Project;
use naves_core::roadnet::polyline_length;
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use naves_export::generate::{Generated, Stages, generate_with, lot_classes};
use naves_export::tools::Tools;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: streets-check <project dir>");
    let dir = Path::new(&dir);
    let project = Project::load(dir).expect("project");
    println!("PROJECT {} {}", project.name, dir.display());
    let pedestrian = ways_of_the_copy(dir, &project);

    let tools = Tools::locate().expect("the DayZ install with the road pieces");
    let stages = Stages {
        vegetation: false,
        forest_objects: false,
        rocks: false,
        power: false,
        // the graph of the built roads, which the pedestrian streets are measured on
        keep_surroundings: true,
        ..Stages::DEFAULT
    };
    let generated = generate_with(dir, &project, &tools, stages, &|_step| {}).expect("build");

    for (family, km) in &generated.stats.km_by_family {
        println!("ROAD km {family} {km:.3}");
    }
    let pedestrian_km: f64 = generated
        .road_graph
        .iter()
        .flat_map(|graph| &graph.stretches)
        .filter(|stretch| stretch.ways.iter().any(|way| pedestrian.contains(way)))
        .map(|stretch| polyline_length(&stretch.points))
        .sum::<f64>()
        / 1000.0;
    println!("ROAD pedestrian_km {pedestrian_km:.3}");
    let mut findings: BTreeMap<&str, usize> = BTreeMap::new();
    for violation in &generated.violations {
        *findings.entry(violation.rule.id()).or_default() += 1;
    }
    for (rule, count) in &findings {
        println!("FINDING {rule} {count}");
    }
    lots(&generated);
    println!(
        "STATS {}",
        serde_json::to_string(&generated.stats).expect("the figures of the roads")
    );
    let (tarmac, settlement) = painted_ground(&generated.surfaces);
    println!("GROUND tarmac_m2 {tarmac:.0} settlement_m2 {settlement:.0}");
    for warning in &generated.warnings {
        println!("WARNING {warning}");
    }
}

/// The `highway=pedestrian` ways of the project's OpenStreetMap copy: what it has, printed, and the ids of its lines
/// (the areas are lots, not roads).
fn ways_of_the_copy(dir: &Path, project: &Project) -> Vec<i64> {
    let copy = project_copy(dir, project).expect("osm copy");
    let data = copy.expect("the project has no OpenStreetMap copy").0;
    let frame = MapGeo::new(project).expect("map frame");
    let window = frame.window(0.0).expect("the map has no window");
    let ways = ways_from(&data, window);
    let pedestrian: Vec<&naves_core::osm::OsmWay> = ways
        .ways
        .iter()
        .filter(|way| way.tags.get("highway").map(String::as_str) == Some("pedestrian"))
        .collect();
    let is_area =
        |way: &&naves_core::osm::OsmWay| way.tags.get("area").map(String::as_str) == Some("yes");
    let areas = pedestrian.iter().filter(|way| is_area(way)).count();
    println!("WAY pedestrian {}", pedestrian.len() - areas);
    println!("WAY pedestrian area {areas}");
    let squares: Vec<_> = data
        .ways
        .values()
        .filter(|way| way.tags.get("place").map(String::as_str) == Some("square"))
        .collect();
    let paved = squares
        .iter()
        .filter(|way| {
            way.tags.get("surface").and_then(|surface| paving(surface)) == Some(Paving::Paved)
        })
        .count();
    println!("WAY square {} paved {paved}", squares.len());
    pedestrian
        .iter()
        .filter(|way| !is_area(way))
        .map(|way| way.id)
        .collect()
}

/// The lots of the build by kind, with their area, and the ones that got tarmac.
fn lots(generated: &Generated) {
    let mut kinds: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
    let mut paved = (0, 0.0);
    if let Some(lots) = generated.lots.as_ref() {
        // as they are painted: a lot that only a street beside it makes paved is soil
        let painted: BTreeMap<String, SurfaceClass> = lot_classes(lots).into_iter().collect();
        for lot in &lots.assessed {
            let entry = kinds.entry(lot.area.kind.id()).or_default();
            entry.0 += 1;
            entry.1 += lot.area.area_m2;
            if painted.get(&lot.area.id) == Some(&SurfaceClass::Tarmac) {
                paved.0 += 1;
                paved.1 += lot.area.area_m2;
            }
        }
    }
    for (kind, (count, area)) in &kinds {
        println!("LOT {kind} {count} area_m2 {area:.0}");
    }
    println!("LOT paved {} area_m2 {:.0}", paved.0, paved.1);
}

/// The area the build painted with tarmac and with a settlement, in square metres.
fn painted_ground(surfaces: &SurfaceGrid) -> (f64, f64) {
    let mut cells: BTreeMap<&str, u64> = BTreeMap::new();
    for row in 0..surfaces.size {
        for col in 0..surfaces.size {
            if let Some(index) = surfaces.cell_index(col, row)
                && let Some(class) = surfaces.class_of(index)
            {
                *cells.entry(class.id()).or_default() += 1;
            }
        }
    }
    let area = |class: SurfaceClass| {
        cells.get(class.id()).copied().unwrap_or(0) as f64 * surfaces.cell_m * surfaces.cell_m
    };
    (area(SurfaceClass::Tarmac), area(SurfaceClass::Settlement))
}
