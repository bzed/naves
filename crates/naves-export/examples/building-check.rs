// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Measures a road rule of the buildings design before it is switched on. It runs the build's whole pipeline twice on a
//! project, without and with the rule, and prints both side by side. It needs the project's data and the DayZ tools.
//!
//! `cargo run --release -p naves-export --example building-check streets <project dir> [dump dir]`
//!
//! `streets` is rule 1 of design 6.6, the small streets: junction pieces by kind, overlays and joins, components, road
//! length by family, lots by surface and every lot whose surface changes (the rule must change none), findings by rule
//! and the time. With a dump directory it also writes `off-*.tsv` and `on-*.tsv` there: the findings, the roads of the
//! features, the measured pieces and the junction pieces, to look places up.
//!
//! The project is built from, never written to by this tool; work on a copy all the same.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    reason = "a developer tool; it talks to its user"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use naves_core::features::FeatureKind;
use naves_core::project::Project;
use naves_core::surface::SurfaceClass;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::tools::Tools;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: building-check streets <project dir> [dump dir]";

/// A rise of the findings of a rule by more than this share is to be looked into.
const LOOK_INTO: f64 = 0.05;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(command), Some(dir)) = (args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    if command != "streets" {
        return Err(USAGE.into());
    }
    let dump = args.next();
    let dir = Path::new(&dir);
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let run = |name: &str, small_streets: bool| -> Result<(Generated, f64)> {
        eprintln!("building with small streets {name}");
        // without the fits kept from earlier builds, so that the two times compare
        let stages = Stages {
            small_streets,
            cache: false,
            ..Stages::DEFAULT
        };
        let started = Instant::now();
        let out = generate_with(dir, &project, &tools, stages, &|_| {})?;
        let seconds = started.elapsed().as_secs_f64();
        if let Some(dump) = &dump {
            write_dump(Path::new(dump), name, &out)?;
        }
        Ok((out, seconds))
    };
    let off = run("off", false)?;
    let on = run("on", true)?;
    print_table(&off, &on);
    print_lots(&off.0, &on.0);
    Ok(())
}

/// Every lot's surface and what decided it, by lot id.
fn lot_surfaces(out: &Generated) -> BTreeMap<String, String> {
    out.lots.as_ref().map_or_else(BTreeMap::new, |lots| {
        lots.classes
            .iter()
            .map(|(id, class)| {
                let source = lots.source_of(id).map_or("", |s| s.id());
                (id.clone(), format!("{class:?} ({source})"))
            })
            .collect()
    })
}

/// The lots by surface, and each lot whose surface differs between the two builds, with its first point.
fn print_lots(off: &Generated, on: &Generated) {
    let by_surface = |out: &Generated| {
        let mut counts = BTreeMap::from([
            ("lots paved".to_string(), 0),
            ("lots grass".to_string(), 0),
            ("lots other".to_string(), 0),
        ]);
        for (_, class) in out.lots.iter().flat_map(|l| &l.classes) {
            let key = match class {
                SurfaceClass::Tarmac => "lots paved",
                SurfaceClass::Grass => "lots grass",
                _ => "lots other",
            };
            *counts.entry(key.to_string()).or_insert(0) += 1;
        }
        counts
    };
    rows("lots by surface", &by_surface(off), &by_surface(on));
    let (a, b) = (lot_surfaces(off), lot_surfaces(on));
    let ids: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let mut changed = 0;
    for id in ids {
        let surface = |of: &BTreeMap<String, String>| {
            of.get(id).cloned().unwrap_or_else(|| "none".to_string())
        };
        let (without, with) = (surface(&a), surface(&b));
        // the class alone: another road may decide the same surface
        if without.split(' ').next() == with.split(' ').next() {
            continue;
        }
        changed += 1;
        let at = off
            .lots
            .iter()
            .flat_map(|l| &l.assessed)
            .find(|a| a.area.id == *id)
            .and_then(|a| a.area.outer.first())
            .copied()
            .unwrap_or_default();
        println!(
            "CHANGED LOT {id} at ({:.0}, {:.0}): {without} -> {with}",
            at.0, at.1
        );
    }
    println!("lots whose surface changes: {changed}");
}

fn findings_by_rule(out: &Generated) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for violation in &out.violations {
        *counts.entry(violation.rule.id().to_string()).or_insert(0) += 1;
    }
    counts
}

/// One row per key of either side: without, with and the difference. A rise above [`LOOK_INTO`] is marked.
fn rows(title: &str, off: &BTreeMap<String, usize>, on: &BTreeMap<String, usize>) {
    println!(
        "\n{title:<40} {:>10} {:>10} {:>10}",
        "without", "with", "diff"
    );
    let keys: BTreeSet<&String> = off.keys().chain(on.keys()).collect();
    for key in keys {
        let a = off.get(key).copied().unwrap_or(0);
        let b = on.get(key).copied().unwrap_or(0);
        let mark = if b as f64 > a as f64 * (1.0 + LOOK_INTO) {
            "  > 5 %"
        } else {
            ""
        };
        println!(
            "{key:<40} {a:>10} {b:>10} {:>+10}{mark}",
            b as i64 - a as i64
        );
    }
    let (a, b): (usize, usize) = (off.values().sum(), on.values().sum());
    println!(
        "{:<40} {a:>10} {b:>10} {:>+10}",
        "total",
        b as i64 - a as i64
    );
}

fn print_table(off: &(Generated, f64), on: &(Generated, f64)) {
    let (a, b) = (&off.0, &on.0);
    rows("junction pieces", &a.junctions.pieces, &b.junctions.pieces);
    let crossings = |out: &Generated| {
        BTreeMap::from([
            ("overlays".to_string(), out.junctions.overlays),
            ("joins".to_string(), out.junctions.joins),
        ])
    };
    rows("crossings without a piece", &crossings(a), &crossings(b));
    let network = |out: &Generated| {
        BTreeMap::from([
            (
                "components before the clean-up".to_string(),
                out.clean.components_before,
            ),
            (
                "components after the clean-up".to_string(),
                out.clean.components_after,
            ),
            ("stretches".to_string(), out.stats.stretches),
            ("road objects".to_string(), out.stats.pieces),
            ("open stretches".to_string(), out.stats.open),
        ])
    };
    rows("network", &network(a), &network(b));
    println!(
        "\n{:<40} {:>10} {:>10}",
        "length by family, km", "without", "with"
    );
    let families: BTreeSet<&String> = a
        .stats
        .km_by_family
        .keys()
        .chain(b.stats.km_by_family.keys())
        .collect();
    let km =
        |out: &Generated, family: &str| out.stats.km_by_family.get(family).copied().unwrap_or(0.0);
    for family in families {
        println!(
            "{family:<40} {:>10.2} {:>10.2}",
            km(a, family),
            km(b, family)
        );
    }
    let total = |out: &Generated| out.stats.km_by_family.values().sum::<f64>();
    println!("{:<40} {:>10.2} {:>10.2}", "total", total(a), total(b));
    rows(
        "findings by rule",
        &findings_by_rule(a),
        &findings_by_rule(b),
    );
    println!(
        "\nnot drivable, m: {:.0} -> {:.0}; paths too steep, m: {:.0} -> {:.0}",
        a.stats.not_drivable_m,
        b.stats.not_drivable_m,
        a.stats.paths_too_steep_m,
        b.stats.paths_too_steep_m
    );
    println!("time, s: {:.0} -> {:.0}", off.1, on.1);
}

fn write_dump(dir: &Path, name: &str, out: &Generated) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut findings = String::new();
    for v in &out.violations {
        writeln!(
            findings,
            "{}\t{:.1}\t{:.1}\t{}",
            v.rule.id(),
            v.at.0,
            v.at.1,
            v.message.replace(['\t', '\n'], " ")
        )?;
    }
    std::fs::write(dir.join(format!("{name}-findings.tsv")), findings)?;
    let mut roads = String::new();
    for f in &out.features {
        if let FeatureKind::Road {
            family,
            bridge,
            roundabout,
            ..
        } = f.kind
        {
            let points: Vec<String> = f
                .points
                .iter()
                .zip(&f.nodes)
                .map(|(p, node)| format!("{node}:{:.1},{:.1}", p.0, p.1))
                .collect();
            writeln!(
                roads,
                "{}\t{family:?}\t{bridge}\t{roundabout}\t{}",
                f.id,
                points.join(" ")
            )?;
        }
    }
    std::fs::write(dir.join(format!("{name}-roads.tsv")), roads)?;
    let mut pieces = String::new();
    for p in &out.pieces {
        writeln!(
            pieces,
            "{:?}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.3}\t{:.3}\t{:.2}",
            p.family, p.start.0, p.start.1, p.end.0, p.end.1, p.grade, p.cross_fall, p.miss_m
        )?;
    }
    std::fs::write(dir.join(format!("{name}-pieces.tsv")), pieces)?;
    let mut junctions = String::new();
    for o in out
        .objects
        .iter()
        .filter(|o| o.model.to_ascii_lowercase().contains("kr_"))
    {
        writeln!(
            junctions,
            "{}\t{:.1}\t{:.1}\t{:.0}",
            o.model, o.x, o.y, o.yaw
        )?;
    }
    std::fs::write(dir.join(format!("{name}-junctions.tsv")), junctions)?;
    Ok(())
}
