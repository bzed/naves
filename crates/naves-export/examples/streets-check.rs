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
//!   stretches whose ways are pedestrian lines.
//! - `FINDING <rule> N` per rule: the findings of the build.
//! - `LOT <kind> N area_m2 A` per kind of lot, and `LOT paved N area_m2 A` over the lots that got tarmac.
//! - `STATS <json>`: every figure of the roads, as `build/report.json` has them (`roads`).
//! - `GROUND tarmac_m2 A settlement_m2 A`: the ground the build painted with tarmac and with a settlement.
//!
//! The vegetation and the objects of the ground are switched off: they are the slow stages and change no figure here.
//! - `WARNING <text>` for every warning of the build.
//!
//! It needs the DayZ install for the road pieces (`Tools::locate`) and the project's own data, like `naves build`.

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    reason = "a measurement program run by hand on the example projects"
)]

use std::collections::BTreeMap;
use std::path::Path;

use naves_core::features::FeatureKind;
use naves_core::heightmap::MapGeo;
use naves_core::lot::{Paving, paving};
use naves_core::osm::{OsmWay, ways_from};
use naves_core::osmcopy::project_copy;
use naves_core::project::Project;
use naves_core::roadnet::polyline_length;
use naves_core::surface::SurfaceClass;
use naves_export::generate::{Stages, generate_with};
use naves_export::tools::Tools;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: streets-check <project dir>");
    let dir = Path::new(&dir);
    let project = Project::load(dir).expect("project");
    println!("PROJECT {} {}", project.name, dir.display());

    // what the project's OpenStreetMap copy has
    let copy = project_copy(dir, &project).expect("osm copy");
    let data = copy.expect("the project has no OpenStreetMap copy").0;
    let frame = MapGeo::new(&project).expect("map frame");
    let window = frame.window(0.0).expect("the map has no window");
    let ways = ways_from(&data, window);
    let pedestrian: Vec<&OsmWay> = ways
        .ways
        .iter()
        .filter(|way| way.tags.get("highway").map(String::as_str) == Some("pedestrian"))
        .collect();
    let (lines, areas): (Vec<&&OsmWay>, Vec<&&OsmWay>) = pedestrian
        .iter()
        .partition(|way| way.tags.get("area").map(String::as_str) != Some("yes"));
    println!("WAY pedestrian {}", lines.len());
    println!("WAY pedestrian area {}", areas.len());
    let squares: Vec<_> = data
        .ways
        .values()
        .filter(|way| way.tags.get("place").map(String::as_str) == Some("square"))
        .collect();
    println!(
        "WAY square {} paved {}",
        squares.len(),
        squares
            .iter()
            .filter(|way| {
                way.tags
                    .get("surface")
                    .and_then(|surface| paving(surface))
                    == Some(Paving::Paved)
            })
            .count()
    );
    let pedestrian_ids: Vec<i64> = pedestrian
        .iter()
        .filter(|way| way.tags.get("area").map(String::as_str) != Some("yes"))
        .map(|way| way.id)
        .collect();

    let tools = Tools::locate().expect("the DayZ install with the road pieces");
    // the vegetation and the objects on the ground are the slow stages and change no figure of this measurement
    let stages = Stages {
        vegetation: false,
        forest_objects: false,
        rocks: false,
        power: false,
        ..Stages::DEFAULT
    };
    let generated = generate_with(dir, &project, &tools, stages, &|step| {
        eprintln!("  {step}");
    })
    .expect("build");

    for (family, km) in &generated.stats.km_by_family {
        println!("ROAD km {family} {km:.3}");
    }
    let pedestrian_km: f64 = generated
        .features
        .iter()
        .filter(|f| pedestrian_ids.contains(&f.way_id))
        .filter(|f| matches!(f.kind, FeatureKind::Road { .. }))
        .map(|f| polyline_length(&f.points))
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

    let mut kinds: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
    let mut paved_lots = (0, 0.0);
    if let Some(lots) = generated.lots.as_ref() {
        for lot in &lots.assessed {
            let entry = kinds.entry(lot.area.kind.id()).or_default();
            entry.0 += 1;
            entry.1 += lot.area.area_m2;
            if lots.class_of(&lot.area.id) == Some(SurfaceClass::Tarmac) {
                paved_lots.0 += 1;
                paved_lots.1 += lot.area.area_m2;
            }
        }
    }
    for (kind, (count, area)) in &kinds {
        println!("LOT {kind} {count} area_m2 {area:.0}");
    }
    println!("LOT paved {} area_m2 {:.0}", paved_lots.0, paved_lots.1);
    // every figure of the roads, as the build reports them: what a revision has is what it prints
    println!(
        "STATS {}",
        serde_json::to_string(&generated.stats).expect("the figures of the roads")
    );

    let cell = generated.surfaces.cell_m;
    let mut cells: BTreeMap<&str, u64> = BTreeMap::new();
    for row in 0..generated.surfaces.size {
        for col in 0..generated.surfaces.size {
            if let Some(index) = generated.surfaces.cell_index(col, row)
                && let Some(class) = generated.surfaces.class_of(index)
            {
                *cells.entry(class.id()).or_default() += 1;
            }
        }
    }
    for class in [SurfaceClass::Tarmac, SurfaceClass::Settlement] {
        let area = cells.get(class.id()).copied().unwrap_or(0) as f64 * cell * cell;
        println!("GROUND {}_m2 {area:.0}", class.id());
    }
    for warning in &generated.warnings {
        println!("WARNING {warning}");
    }
}
