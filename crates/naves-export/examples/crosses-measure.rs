// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
//
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The measurement of the crosses: it builds a project the way `naves build` does (without the export, so without
//! binarize, Proton or the game) and prints what the stage came to.
//!
//! `cargo run --release -p naves-export --example crosses-measure -- <project dir>`
//!
//! The lines:
//!
//! - `REPORT <json>`: the `crosses` section of `build/report.json`.
//! - `CROSS <id> <model> <x> <y> height_m <h> <shown|assumed|wayside|shrine>` for every cross of the map; a summit
//!   cross is `shown` when OpenStreetMap gives it a `summit:cross` or a `man_made=cross` beside it.
//! - `PEAK <id> <name>`, the name of the summit of a summit cross, and `NO_NAME` when it has none.
//! - `WARNING <text>` for every warning of the build.
//! - `TIME <name> calls <n> total <s> max <s>` for the stage, and `WALL <s>` for the whole generation.

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    reason = "a measurement program run by hand on the example projects"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use naves_core::objects::ObjectId;
use naves_core::project::Project;
use naves_export::generate::{Stages, generate_with};
use naves_export::timing::with_timings;
use naves_export::tools::Tools;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: crosses-measure <project dir>");
    let dir = Path::new(&dir);
    let project = Project::load(dir).expect("project");
    println!("PROJECT {}", project.name);
    let tools = Tools::locate().expect("the DayZ install with the models of the crosses");
    let started = Instant::now();
    let (generated, timings) = with_timings(|| {
        generate_with(dir, &project, &tools, Stages::DEFAULT, &|_| {}).expect("build")
    });
    println!("WALL {:.1}", started.elapsed().as_secs_f64());
    for line in timings.table().lines().filter(|line| {
        line.starts_with("TIME stage.crosses") || line.starts_with("TIME stage.vegetation")
    }) {
        println!("{line}");
    }
    let report = generated.cross_report.unwrap_or_default();
    println!("REPORT {}", serde_json::to_string(&report).expect("json"));
    // the tags of the elements of the copy, for the names and for how a cross came to be
    let data = naves_core::osmcopy::project_data(dir, &project)
        .expect("the copy")
        .unwrap_or_default();
    let frame = naves_core::heightmap::MapGeo::new(&project).expect("the frame");
    let cross_points: Vec<(f64, f64)> = data
        .nodes
        .values()
        .filter(|n| n.tags.get("man_made").is_some_and(|v| v == "cross"))
        .filter_map(|n| frame.to_map(n.lat, n.lon).ok())
        .collect();
    let reach = naves_core::crosses::CROSS_POINT_REAL_M * project.scale.horizontal;
    let tags_of = |id: &ObjectId| -> BTreeMap<String, String> {
        let node: i64 = id
            .feature
            .rsplit('/')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or_default();
        data.nodes
            .get(&node)
            .map(|n| n.tags.clone())
            .unwrap_or_default()
    };
    for (object, zero) in generated
        .crosses
        .objects
        .iter()
        .zip(&generated.crosses.zeros_m)
    {
        let Some(id) = object.id.as_ref() else {
            continue;
        };
        let tags = tags_of(id);
        let listed: Vec<String> = tags.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let summit = object.model == naves_core::crosses::SUMMIT_CROSS.path;
        let height = naves_core::crosses::cross_model(&object.model)
            .map_or(0.0, naves_core::crosses::CrossModel::height)
            * object.scale;
        let kind = if !summit {
            match tags.get("historic").map(String::as_str) {
                Some("wayside_shrine") => "shrine".to_string(),
                _ => "wayside_cross".to_string(),
            }
        } else if tags.get("summit:cross").is_some_and(|v| v == "yes") {
            "summit cross, by tag".to_string()
        } else {
            let near = cross_points
                .iter()
                .map(|(x, y)| (x - object.x).hypot(y - object.y))
                .fold(f64::INFINITY, f64::min);
            if near <= reach {
                format!("summit cross, by point {near:.0} m")
            } else {
                "summit cross, assumed".to_string()
            }
        };
        println!(
            "CROSS {} {kind} at {:.1},{:.1} height_m {height:.2} ground_m {zero:.1} tags {}",
            id,
            object.x,
            object.y,
            listed.join(",")
        );
    }
    for warning in &generated.warnings {
        println!("WARNING {warning}");
    }
}
