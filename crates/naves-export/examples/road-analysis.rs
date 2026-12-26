// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The measurement of `docs/research/2026-11-10-road-alignment.md`: it breaks the road violations of the
//! Berchtesgaden example down by cause. It needs the example's data (`examples/berchtesgaden/README.md`) and
//! the DayZ tools.
//!
//! `cargo run --release -p naves-export --example road-analysis [terrain_size]`
//!
//! `BYPASSES=on|off` overrides the switch of the bypass step (`CLEAN bypass` and `CLEAN bypass_kept` lines).
//!
//! `STAGES=off|plan|smooth|plan+smooth` chooses the optional stages of the road graph; the build's own
//! switches decide when it is not set. With planning on, the stage runs **twice**: once here for its
//! reports and the node check, and once inside the placement (`plan_roads_with` fits its own graph), so
//! `TIMING placement with dips` includes a second full planning run (35 to 42 s on the 512 example)
//! and the placement times are **not comparable across `STAGES`**; `TIMING reroute` is measured once,
//! cleanly. `PLAN_STEEP` is per planned zone, not per leg (see its comment below).
//!
//! `NAVES_RAIL=on|off` runs the build's whole pipeline once ([`naves_export::generate::generate_with`]) with the rail
//! stage on or off and prints a `BUILD` block (the road numbers and the findings by rule, for comparing an on run with an
//! off run) and a `RAIL` block (the build's rail report, the fit tolerances, the object counts and every rail finding
//! grouped by rule with the ten worst). Without the variable nothing of it runs. `NAVES_RAIL_ONLY=1` ends the run after
//! the block. The height solve of that build is the one `NAVES_HEIGHT_SOLVE` names.
//!
//! `NAVES_WATER=on|off` chooses the water stage, for that build and for the placement of the road measurement below (which
//! digs no beds, so its ground is the one without them); unset it is the
//! build's own switch (`WATER_ENABLED`). Setting it runs the whole build as `NAVES_RAIL` does (with the rails as the
//! build has them unless that is set too) and prints a `WATER` block: the number of spans the crossings take of the
//! reaches and the measures of `water` in `build/report.json`, or `WATER none` where the build has no water.
//!
//! That build also takes `NAVES_VEGETATION=on|off` and `NAVES_POWER=on|off` (unset: the build's switches). With the water
//! stage on it prints what roads and railways lack to the channels as `WATERRUN` and `WATERSUM` lines, and
//! `NAVES_FINDINGS=1` prints every finding as `FINDING <rule> <x> <y> <message>`. `BUILD digest` is one number of the
//! final heights, the objects with their tilt, the ground and the findings, to compare two builds.
//!
//! The road measurement below carries the railways as a build does; `NAVES_RAIL=off` measures the roads alone.
//!
//! `NAVES_HEIGHT_SOLVE=joints|grid` chooses the height solve the run measures. `joints` (the default) is the
//! build's per-joint solve and the terrain shaped to it; `grid` is the build's grid height solve (`[roads]
//! height_solve = "grid"`), which prints `GRIDSOLVE unknowns U rows R nonzeros N solver S s total T s`, one
//! `GRIDSOLVE rule <rule> findings F max A` per rule the solve gave way on, and the ten largest findings as
//! `GRIDSOLVE worst <rule> at (x, y) amount A road <stretch>`.
//!
//! Both solves end in a `JUDGE` block measured by the same code from the final terrain: `JUDGE solve
//! <joints|grid>`, the earthwork against the original ground (`JUDGE earth cut_m3 C fill_m3 F deepest_cut D
//! highest_fill H`), and, sampled every `cell/2` m along every road, `JUDGE road_to_original |g1-g0| p50 .. p90 ..
//! p99 .. max .. n ..` (how far the built terrain is from the original where the road runs), `JUDGE grade ..` and
//! `JUDGE grade_over_ceiling share S` with `JUDGE grade_over_ceiling_by_kind <family> share S n N` (the grade along
//! the road against the ceiling of the family that sets it), `JUDGE lean ..` (the fall across the road) with the ten
//! largest samples as `JUDGE lean_worst at (x, y) lean L road <stretch>` and the share of samples that lean more than
//! 0.10 (`JUDGE lean_over_0.10 share S`), and for the named bridge sites `JUDGE bridge <way> span <n>
//! end_step_first .. end_step_second ..`, `none` for a way the placement gave no span. `HEIGHTMAP_DUMP=<path>`
//! writes the final heights as little-endian `f32` bytes, for the byte-identity check of two runs.

#![expect(
    clippy::indexing_slicing,
    clippy::print_stdout,
    clippy::expect_used,
    clippy::manual_midpoint,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::similar_names,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::float_cmp,
    clippy::cast_possible_wrap,
    clippy::print_stderr,
    clippy::needless_range_loop,
    clippy::items_after_statements,
    reason = "a measuring tool for developers; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use naves_core::bridgeground::{BridgeSpan, bridge_spans};
use naves_core::catalog::PieceCatalog;
use naves_core::checks::{
    DriveState, MAX_MISS_M, PieceCheck, check_roads_on_terrain, check_walkable,
};
use naves_core::conform::{
    AreaPatch, Conformed, FILL_SLOPE_MAX, MAX_EARTHWORK_M, conform_bridges, conform_held,
    spans_above_underside,
};
use naves_core::dem::Dem;
use naves_core::dips::DipAction;
use naves_core::gridsolve::{GridCrossing, GridFinding, GridInput, solve_grid};
use naves_core::heightmap::{Heightmap, MapGeo, build_heightmap};
use naves_core::junctions::{HOLD_M, Junctions};
use naves_core::limits::{
    CROSS_FALL_LIMIT, drive_grade, grade_aim, grade_ceiling, min_vertical_radius,
};
use naves_core::lot::{
    LOTS_ENABLED, LotArea, LotKind, LotReport, Outcome, centre, contains, edge_distance,
};
use naves_core::netclean::{CleanReport, CutAccess, Switches};
use naves_core::osm::ways_from;
use naves_core::osmcopy::project_data;
use naves_core::profile::{
    HoldRule, Profiles, RoadStrip, chain_holds, chain_holds_unchecked, solve_profiles,
};
use naves_core::project::Project;
use naves_core::render::{Overlay, RenderRequest, render_topdown};
use naves_core::reroute::{KeptReason, PLAN_STEEPER_MARGIN, ZoneOutcome};
use naves_core::roadplace::PlacedKind;
use naves_core::surface::LoadedSources;
use naves_core::validate::{Rule, bridge_end_steps, check_roads, lot_violations};
use naves_export::catalog_read::road_catalog;
use naves_export::generate::{
    FittedGraph, Placed, Stages, fitted_graph_switched, place_once, plan_roads_as_built_switched,
};
use naves_export::tools::Tools;

fn len(p: &PieceCheck) -> f64 {
    (p.end.0 - p.start.0).hypot(p.end.1 - p.start.1)
}

fn pct(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let i = ((values.len() - 1) as f64 * q).round() as usize;
    values[i]
}

struct Rec {
    slot: usize,
    cause: &'static str,
    len: f64,
    miss: f64,
    kink: f64,
    cap_d: f64,
}

struct Cf {
    slope: f64,
    len: f64,
    up: f64,
    mid: f64,
    down: f64,
    extent: Option<f64>,
}

fn dist_line(label: &str, mut v: Vec<f64>, thresholds: &[f64]) {
    let n = v.len();
    let (p50, p90, max) = (pct(&mut v, 0.5), pct(&mut v, 0.9), pct(&mut v, 1.0));
    let over: Vec<String> = thresholds
        .iter()
        .map(|t| format!(">{t}: {}", v.iter().filter(|x| **x > *t).count()))
        .collect();
    println!(
        "SIZE {label:32} n {n:5} p50 {p50:8.2} p90 {p90:8.2} max {max:8.2} | {}",
        over.join(", ")
    );
}

/// Distance from a point to a segment and the parameter of the closest point.
fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy), t)
}

#[derive(Default, Clone, Copy)]
struct Stat {
    n: usize,
    m: f64,
}

struct Seg {
    strip: usize,
    index: usize,
    along: f64,
    a: (f64, f64, f64),
    b: (f64, f64, f64),
    bridge: bool,
}

/// A stage switch from the environment variable `name`, whose value is `value`: `on`, `off`, or the build's own
/// `default` where it is not set.
fn switch_from(name: &str, value: Option<&str>, default: bool) -> Result<bool, String> {
    match value {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(other) => Err(format!("{name} must be on or off, not {other:?}")),
        None => Ok(default),
    }
}

/// [`switch_from`] of the variable `name`; another value than `on` or `off` ends the run.
fn switch(name: &str, default: bool) -> bool {
    let value = std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
    switch_from(name, value.as_deref(), default).unwrap_or_else(|message| {
        eprintln!("{message}");
        std::process::exit(2);
    })
}

/// The stages of the road graph from `STAGES` (`off`, `plan`, `smooth` or `plan+smooth`), the rail stage from
/// `NAVES_RAIL` (`off` measures the roads without the railways, on is what a build does), the water stage from
/// `NAVES_WATER` (`on` or `off`) and `NAVES_CORRIDOR=off` (the corridor
/// step left out): the build's own switches when
/// the variables are not set.
fn stages_from_env() -> Stages {
    // the lot stage: `LOTS=on` or `LOTS=off` overrides the constant
    let lots = match std::env::var("LOTS").ok().as_deref() {
        Some("on") => true,
        Some("off") => false,
        _ => LOTS_ENABLED,
    };
    // the railways are on as in a build, unless `NAVES_RAIL=off` asks for the road-only graph
    let base = Stages {
        rail: switch("NAVES_RAIL", Stages::DEFAULT.rail),
        water: switch("NAVES_WATER", Stages::DEFAULT.water),
        // `NAVES_CORRIDOR=off` leaves the corridor step out: what the build is without it
        corridor: std::env::var("NAVES_CORRIDOR").ok().as_deref() != Some("off")
            && Stages::DEFAULT.corridor,
        lots,
        // the road analysis measures the roads, not the trees or the power lines
        vegetation: false,
        power: false,
        ..Stages::DEFAULT
    };
    let Ok(value) = std::env::var("STAGES") else {
        return base;
    };
    match value.as_str() {
        "off" => Stages {
            reroute: false,
            smooth: false,
            ..base
        },
        "plan" => Stages {
            reroute: true,
            smooth: false,
            ..base
        },
        "smooth" => Stages {
            reroute: false,
            smooth: true,
            ..base
        },
        "plan+smooth" => Stages {
            reroute: true,
            smooth: true,
            ..base
        },
        other => {
            eprintln!("STAGES must be off, plan, smooth or plan+smooth, not {other:?}");
            std::process::exit(2);
        }
    }
}

/// The simplification switches: the constants, with `BYPASSES=on|off` overriding the bypass step.
fn switches_from_env() -> Switches {
    let bypasses = match std::env::var("BYPASSES").ok().as_deref() {
        Some("on") => true,
        Some("off") => false,
        Some(other) => {
            eprintln!("BYPASSES must be on or off, not {other:?}");
            std::process::exit(2);
        }
        None => Switches::DEFAULT.bypasses,
    };
    println!("SWITCHES bypasses={bypasses}");
    Switches {
        bypasses,
        ..Switches::DEFAULT
    }
}

fn main() {
    let t0 = Instant::now();
    let solve = solve_from_env();
    let size: Option<u32> = std::env::args().nth(1).and_then(|s| s.parse().ok());
    let dir = Path::new("examples/berchtesgaden");
    let mut project = Project::load(dir).expect("project");
    if let Some(size) = size {
        project.grid.terrain_size = size;
        project.grid.land_size = size / 8;
    }
    let tools = Tools::locate().expect("tools");
    let thread_count =
        naves_export::threads::threads(None, &|key| std::env::var_os(key)).expect("threads");
    if std::env::var("NAVES_RAIL_FIT").is_ok() {
        naves_export::threads::in_pool(thread_count, || rail_fit_probe(dir, &project, &tools))
            .expect("pool");
        return;
    }
    if std::env::var_os("NAVES_RAIL").is_some() || std::env::var_os("NAVES_WATER").is_some() {
        rail_measure(dir, &mut project, &tools, solve == Solve::Grid);
        if std::env::var("NAVES_RAIL_ONLY").is_ok() {
            return;
        }
    }
    naves_export::threads::in_pool(thread_count, move || {
        road_analysis_rest(dir, &project, &tools, solve, t0);
    })
    .expect("pool");
}

fn road_analysis_rest(dir: &Path, project: &Project, tools: &Tools, solve: Solve, t0: Instant) {
    let dem_files: Vec<_> = project.sources.dem.iter().map(|p| dir.join(p)).collect();
    let dem = Dem::open(&dem_files).expect("dem");
    let t_dem = t0.elapsed();
    let base = build_heightmap(project, &dem).expect("heightmap");
    let t_base = t0.elapsed();
    // shift study from a dump of the strips: skips the placing
    if let Ok(path) = std::env::var("SHIFT_LOAD") {
        let strips = load_strips(&path);
        if std::env::var("JUNCTION_ONLY").is_err() {
            shift_study(&strips, &base);
        }
        if std::env::var("JUNCTION_STUDY").is_ok() {
            match load_graph(&format!("{path}.graph")) {
                Some(g) => junction_study(&strips, &base, &g),
                None => eprintln!("no graph dump {path}.graph: re-dump with SHIFT_DUMP"),
            }
        }
        return;
    }
    let frame = MapGeo::new(project).expect("frame");
    let window = frame.window(100.0).expect("window");
    let data = project_data(dir, project).expect("osm data");
    let ways = data
        .as_deref()
        .map(|d| ways_from(d, window))
        .unwrap_or_default();
    // what the build reads (the way edits applied, the railways with the rail stage on): the fit, the placement and the
    // corridor block all run on it, so that every figure is the build's
    let stages = stages_from_env();
    let mut read = naves_export::generate::read_as_built(
        dir,
        project,
        &frame,
        stages.rail,
        stages.water,
        data.as_deref(),
        &|_| {},
    )
    .expect("read as built");
    if std::env::var("NO_RINGS").is_ok() {
        // the roads as they were placed before roundabouts were rings: every ring is a set of ordinary roads
        for feature in read.features_mut() {
            if let naves_core::features::FeatureKind::Road { roundabout, .. } = &mut feature.kind {
                *roundabout = false;
            }
        }
    }
    // the roads alone, for the reports that look up a road
    let features: Vec<naves_core::features::Feature> = read
        .features()
        .iter()
        .filter(|f| matches!(f.kind, naves_core::features::FeatureKind::Road { .. }))
        .cloned()
        .collect();
    let catalog = road_catalog(tools, &tools.cache_dir).expect("catalog");
    // the fits this run makes after the build are kept for the next run, in the same folder the build uses
    let catalog = match naves_export::fitcache::store(tools.durable_cache_dir(), true, &|key| {
        std::env::var_os(key)
    }) {
        Some(fits) => catalog.with_fit_store(fits),
        None => catalog,
    };
    let t_read = t0.elapsed();
    let sources =
        LoadedSources::open_with(project, dir, &|_| {}, data.as_deref()).expect("sources");
    let lakes = sources
        .osm
        .as_ref()
        .map_or(&[][..], |o| o.polygons.as_slice());
    let in_water = naves_core::validate::water_test(lakes, &frame);
    let streams = read.water().to_vec();
    // the stages (`STAGES`, and `LOTS` for the lot stage), and the lot areas of the same extract the ground is
    // decided from
    let lots_on = stages.lots;
    println!(
        "STAGES reroute={} smooth={} lots={lots_on}",
        stages.reroute, stages.smooth
    );
    let (lot_areas, skipped_lots) = sources
        .osm
        .as_ref()
        .map_or((Vec::new(), 0), |land| naves_core::lot::areas(land, &frame));
    // what `lot::areas` skipped and the rings the extract reader could not make an area of: the build's warning sums
    // the same two counts
    let skipped_rings = sources
        .osm
        .as_ref()
        .map_or(0, |land| land.skipped_lot_rings);
    println!("LOT_SKIPPED {}", skipped_lots + skipped_rings);
    let holes_dropped: usize = lot_areas.iter().map(|area| area.holes_dropped).sum();
    println!("LOT_HOLES {holes_dropped}");
    let switches = switches_from_env();
    let FittedGraph {
        graph: widened,
        built,
        rails: _,
        duplicates,
        underpasses: _,
        levelled,
        ramps,
        clean,
        smooth,
        smooth_time,
        reroute,
        reroute_time,
        lots: _,
        lots_time,
        bridges,
        water_lines: _,
        corridor,
        rail_fit,
        water_nodes: _,
        water_as_built: _,
    } = fitted_graph_switched(
        read.features(),
        read.changes(),
        &catalog,
        &base,
        stages,
        &in_water,
        &streams,
        &lot_areas,
        read.bridge_water(),
        switches,
        None,
        None,
    );
    if stages.rail {
        // the railways of the build's features, for the crossings the corridor block counts
        let rails =
            naves_core::roadnet::split_rails(&naves_core::roadnet::build_graph(read.features())).1;
        // the same railways as the build placed them (the lines the fit chose), for the crossings of the moved roads with them
        // the ways of the abandoned trackbeds, as the build's `trackbed_ways` has them
        let bed_ways: std::collections::BTreeSet<i64> = read
            .features()
            .iter()
            .filter(|f| {
                matches!(
                    f.kind,
                    naves_core::features::FeatureKind::Rail {
                        trackbed_only: true,
                        ..
                    }
                )
            })
            .map(|f| f.way_id)
            .collect();
        let placed = rail_fit.as_ref().map(|fit| {
            let mut placed = rails.clone();
            placed.stretches.clone_from(&fit.stretches);
            placed
        });
        corridor_runs(
            corridor.as_ref(),
            &widened,
            &rails,
            placed.as_ref(),
            &bed_ways,
            read.bridge_water(),
            &catalog,
        );
    }
    if lots_on {
        // the lot stage's own work (the assessment, the groups and the surface decision), not the clean-up, the
        // shaping or the painting: see `FittedGraph::lots_time`
        println!("TIMING lots {:.1} s", lots_time.as_secs_f64());
    }
    if reroute.is_some() {
        println!("TIMING reroute {:.1} s", reroute_time.as_secs_f64());
    }
    if let Some(report) = &reroute {
        // the point count of the graph before and after the stage: the write-back changes the density of the
        // moved lines as well as their shape, and this is the number to watch against the placement time
        println!(
            "PLAN_POINTS before the stage {} after the stage {}",
            report.points_before, report.points_after
        );
        println!(
            "PLAN_SAMPLE_ROUTES {} (planned routes the write-back keeps at every sample of the search)",
            report.kept_sampled_routes
        );
    }
    if smooth.is_some() {
        println!("TIMING smooth {:.1} s", smooth_time.as_secs_f64());
    }
    if let Some(report) = &reroute {
        // what the planning did: the totals, every kept zone and the zones planned steeper than drawn by
        // more than the margin. `PLAN_STEEP` is **per zone, not per leg**: the report carries the zone's
        // grades (the steepest step of its planned profiles against the zone's *mean* drawn grade) and no
        // per-leg records, so kept zones with a planned leg are skipped and the count can differ from the
        // summary's steeper legs.
        println!("PLAN {}", report.summary());
        for reason in [
            KeptReason::NoRoute,
            KeptReason::BlockedByWater,
            KeptReason::BlockedByRoad,
            KeptReason::Held,
        ] {
            println!("PLAN_REASON {} {}", reason.id(), report.kept(reason));
        }
        for z in &report.zones {
            if let ZoneOutcome::Kept { reason, .. } = &z.outcome {
                // `radius_after_m` covers only the planned legs: a kept zone where part moved is shown
                // with the tighter of the drawn and planned radii, one that stood still with the drawn one
                let radius = if z.max_stray_m <= 0.0 {
                    z.radius_before_m
                } else {
                    z.radius_before_m.min(z.radius_after_m)
                };
                println!(
                    "PLAN_KEPT {} {} {:.1} {:.1} {:.1}",
                    z.id,
                    reason.id(),
                    z.at.0,
                    z.at.1,
                    radius
                );
            }
        }
        for z in &report.zones {
            if matches!(z.outcome, ZoneOutcome::Planned)
                && z.planned_grade - z.drawn_grade > PLAN_STEEPER_MARGIN
            {
                println!(
                    "PLAN_STEEP {} {:.1} {:.1} drawn {:.3} planned {:.3} limit {:.3} relax {}",
                    z.id,
                    z.at.0,
                    z.at.1,
                    z.drawn_grade,
                    z.planned_grade,
                    z.grade_limit,
                    z.relax_steps
                );
            }
        }
    }
    if smooth.is_some() || reroute.is_some() {
        // the nodes of the graph against the graph without the stages: by how many stretch ends meet there
        // (a node where only two meet may move with the road inside a curve zone; junctions, dead ends and bridge
        // and tunnel ends must not), and the point counts
        let ends = |g: &naves_core::roadnet::RoadGraph| {
            let mut at: BTreeMap<i64, ((f64, f64), usize, bool, bool)> = BTreeMap::new();
            for s in &g.stretches {
                for (node, p) in [
                    (s.start, s.points.first().copied()),
                    (s.end, s.points.last().copied()),
                ] {
                    if let Some(p) = p {
                        let e = at.entry(node).or_insert((p, 0, false, false));
                        e.1 += 1;
                        e.2 |= s.bridge;
                        e.3 |= s.tunnel;
                    }
                }
            }
            at
        };
        let plain = fitted_graph_switched(
            read.features(),
            read.changes(),
            &catalog,
            &base,
            Stages {
                rail: stages.rail,
                reroute: false,
                smooth: false,
                lots: stages.lots,
                vegetation: false,
                power: false,
                ..Stages::DEFAULT
            },
            &in_water,
            &streams,
            &lot_areas,
            read.bridge_water(),
            switches,
            None,
            None,
        );
        let (after, before) = (ends(&built), ends(&plain.built));
        // classes: two-stretch, junction, dead end, bridge end, tunnel end
        let mut totals = [0_usize; 5];
        let mut moved = [0_usize; 5];
        let mut furthest = 0.0_f64;
        for (node, (p, count, bridge, tunnel)) in &after {
            let class = if *bridge {
                3
            } else if *tunnel {
                4
            } else if *count >= 3 {
                1
            } else if *count == 1 {
                2
            } else {
                0
            };
            totals[class] += 1;
            if let Some((q, _, _, _)) = before.get(node) {
                let d = (p.0 - q.0).hypot(p.1 - q.1);
                if d > 1e-6 {
                    moved[class] += 1;
                    furthest = furthest.max(d);
                    if smooth.is_some() {
                        println!(
                            "SMOOTH_NODE {node} class {class} at ({:.1}, {:.1}) moved {d:.2} m",
                            q.0, q.1
                        );
                    }
                }
            }
        }
        if smooth.is_some() {
            println!(
                "SMOOTH_NODES two_stretch {} moved {} furthest_m {furthest:.2}",
                totals[0], moved[0]
            );
            println!(
                "SMOOTH_FIXED junctions {} moved {}, dead ends {} moved {}, bridge ends {} moved {} (all must be 0)",
                totals[1], moved[1], totals[2], moved[2], totals[3], moved[3]
            );
        }
        if reroute.is_some() {
            // with both stages on the counts cover the stages together: the nodes are compared with the
            // graph without either stage, so a move cannot be told apart by which stage made it
            let both = if smooth.is_some() {
                "; both stages were on, the smoothing's moves are in these counts too"
            } else {
                ""
            };
            println!(
                "PLAN_FIXED junctions moved {}, dead ends moved {}, bridge ends moved {}, tunnel ends moved {} (all must be 0{both})",
                moved[1], moved[2], moved[3], moved[4]
            );
        }
        if let Some(report) = &smooth {
            let points = |g: &naves_core::roadnet::RoadGraph| -> usize {
                g.stretches.iter().map(|s| s.points.len()).sum()
            };
            println!(
                "SMOOTH_POINTS before {} (graph without the stage) fitted {} after the drop {} (graph {})",
                report.points_before,
                report.points_fitted,
                report.points_after,
                points(&built)
            );
        }
    }
    if let Ok(spot) = std::env::var("NEARDUMP") {
        // NEARDUMP=x,y: every stretch of the graph before the clean-up (PRE), after it (OSM) and fitted (FIT) within 40 m
        // of the spot
        let v: Vec<f64> = spot.split(',').filter_map(|p| p.parse().ok()).collect();
        let pre = {
            let (flat, _) = naves_core::roadnet::collapse_small_rings(
                &naves_core::roadnet::build_graph(&features),
                &|f| catalog.tightest_arc(f),
            );
            naves_core::roadnet::drop_duplicates(&flat).0
        };
        for (label, g) in [("PRE", &pre), ("OSM", &built), ("FIT", &widened)] {
            for s in &g.stretches {
                let near = s
                    .points
                    .windows(2)
                    .any(|w| seg_dist((v[0], v[1]), w[0], w[1]).0 < 40.0);
                if near {
                    println!(
                        "NEAR {label} {} nodes {}-{} bridge {} layer {} family {:?} {:?}",
                        s.id, s.start, s.end, s.bridge, s.layer, s.family, s.points
                    );
                }
            }
        }
        if std::env::var("FITONLY").is_ok() {
            return;
        }
    }
    {
        let total: f64 = duplicates.iter().map(|d| d.to_m - d.from_m).sum();
        println!(
            "DUPLICATES dropped parts {} total {:.0} m",
            duplicates.len(),
            total
        );
        let mut by_length: Vec<_> = duplicates.iter().collect();
        by_length.sort_by(|a, b| (b.to_m - b.from_m).total_cmp(&(a.to_m - a.from_m)));
        for d in by_length.iter().take(5) {
            println!(
                "DUPLICATES {} along {} {:.0} m at ({:.0}, {:.0})",
                d.stretch,
                d.kept,
                d.to_m - d.from_m,
                d.at.0,
                d.at.1
            );
        }
    }
    if let Some(s) = &smooth {
        // what the smoothing did: the totals, every stretch that has tight length, every zone
        println!("SMOOTH {}", s.summary());
        println!(
            "SMOOTH totals chains {} max_move_m {:.3} max_outward_m {:.3} tight_before_m {:.1} tight_after_m {:.1} skipped_short {} kept {} widen_failed {}",
            s.chains,
            s.max_move_m,
            s.max_outward_m,
            s.tight_before_m,
            s.tight_after_m,
            s.skipped_short,
            s.kept.len(),
            s.widen_failed.len()
        );
        for p in s
            .per_stretch
            .iter()
            .filter(|p| p.tight_before_m > 0.0 || p.tight_after_m > 0.0)
        {
            println!(
                "SMOOTH_STRETCH {} tight_before_m {:.1} tight_after_m {:.1} max_move_m {:.2} max_outward_m {:.2}",
                p.id, p.tight_before_m, p.tight_after_m, p.max_move_m, p.max_outward_m
            );
        }
        for z in &s.zones {
            println!(
                "SMOOTH_ZONE at ({:.1}, {:.1}) stretches {} before {:.1} after {:.1} wanted {:.1} outward {:.2} inward {:.2} reached {} plate {} blocked {}",
                z.at.0,
                z.at.1,
                z.stretches.join(","),
                z.radius_before_m,
                z.radius_after_m,
                z.radius_wanted_m,
                z.max_outward_m,
                z.max_inward_m,
                z.reached,
                z.plate_candidate,
                z.blocked_by_water
            );
        }
        for (id, why) in &s.kept {
            println!("SMOOTH_KEPT {id} {why}");
        }
    } else {
        println!("SMOOTH off");
    }
    println!("LEVELLED {}", levelled.len());
    for l in &levelled {
        println!(
            "LEVELLED {} over {} at ({:.1}, {:.1}) {:.1} m{}",
            l.bridge,
            l.road,
            l.at.0,
            l.at.1,
            l.height_m,
            if l.line.is_some() {
                " keeping its line"
            } else {
                ""
            }
        );
    }
    println!("RAMP_DROPPED {}", ramps.len());
    for r in &ramps {
        println!(
            "RAMP_DROPPED {} between {} and {} at ({:.1}, {:.1})",
            r.ramp, r.bridge, r.road, r.at.0, r.at.1
        );
    }
    {
        // what the clean-up of the graph did: one count per rule, and the connected components
        for (rule, count) in [
            (
                "road_roundabout_collapsed",
                clean.roundabouts.iter().filter(|r| r.roundabout).count(),
            ),
            (
                "road_loop_collapsed",
                clean.roundabouts.iter().filter(|r| !r.roundabout).count(),
            ),
            ("road_sidepath_dropped", clean.sidepaths.len()),
            ("road_stub_dropped", clean.stubs.len()),
            ("road_carriageways_merged", clean.carriageways.len()),
            ("road_carriageways_kept", clean.carriageways_kept.len()),
            ("road_island_collapsed", clean.islands.len()),
            ("road_island_kept", clean.islands_kept.len()),
            ("road_bypass_dropped", clean.bypasses.len()),
            ("road_bypass_kept", clean.bypasses_kept.len()),
            ("road_junctions_merged", clean.merged.len()),
            ("road_junctions_not_merged", clean.not_merged.len()),
            ("bridge_approach_made", clean.approaches.len()),
            ("bridge_end_at_junction", clean.no_approach.len()),
        ] {
            println!("CLEAN {rule} {count}");
        }
        for a in &clean.approaches {
            println!(
                "CLEAN approach {} end {} {:?} moved {:?} at ({:.1}, {:.1})",
                a.bridge, a.end, a.kind, a.moved, a.at.0, a.at.1
            );
        }
        for n in &clean.no_approach {
            println!(
                "CLEAN no_approach {} end {} {} at ({:.1}, {:.1})",
                n.bridge, n.end, n.reason, n.at.0, n.at.1
            );
        }
        // what no rule reports: the speck points removed (each with its stretch), the clusters of close junctions
        // that were left alone, the components after each step and the drivable length
        println!("CLEAN sidepaths_kept {}", clean.sidepaths_kept.len());
        for k in &clean.sidepaths_kept {
            println!(
                "CLEAN sidepath_kept {} beside {} at ({:.0}, {:.0}): {}",
                k.stretch, k.road, k.at.0, k.at.1, k.reason
            );
        }
        println!("CLEAN sidepaths {}", clean.sidepaths.len());
        for d in &clean.sidepaths {
            println!(
                "CLEAN sidepath {} beside {} from {:.0} to {:.0} m ({:.0} m) at ({:.0}, {:.0}) connectors {:?}",
                d.stretch,
                d.road,
                d.from_m,
                d.to_m,
                d.to_m - d.from_m,
                d.at.0,
                d.at.1,
                d.connectors
            );
        }
        for c in &clean.carriageways {
            println!(
                "CLEAN carriageway a {:?} b {:?} into {:?} dropped {:?} run {:.0} m moved {:.1} m at ({:.0}, {:.0})",
                c.a, c.b, c.into, c.dropped, c.run_m, c.moved_m, c.at.0, c.at.1
            );
        }
        for k in &clean.carriageways_kept {
            println!(
                "CLEAN carriageway_kept a {:?} b {:?} at ({:.0}, {:.0}): {}",
                k.a, k.b, k.at.0, k.at.1, k.reason
            );
        }
        for i in &clean.islands {
            println!(
                "CLEAN island dropped {:?} spine {:?} moved {:?} arms {} area {:.0} m2 at ({:.0}, {:.0})",
                i.dropped,
                i.spine,
                i.moved
                    .iter()
                    .map(|m| (m.node, m.onto, m.by_m))
                    .collect::<Vec<_>>(),
                i.arms,
                i.area_m2,
                i.at.0,
                i.at.1
            );
        }
        for k in &clean.islands_kept {
            println!(
                "CLEAN island_kept {:?} at ({:.0}, {:.0}): {}",
                k.stretches, k.at.0, k.at.1, k.reason
            );
        }
        for d in &clean.bypasses {
            println!(
                "CLEAN bypass dropped {:?} road {} length {:.1} m way {:.1} m reach {:.1} m at ({:.0}, {:.0})",
                d.dropped, d.road, d.length_m, d.way_m, d.reach_m, d.at.0, d.at.1
            );
        }
        for k in &clean.bypasses_kept {
            println!(
                "CLEAN bypass_kept {:?} road {} at ({:.0}, {:.0}): {}",
                k.stretches, k.road, k.at.0, k.at.1, k.reason
            );
        }
        println!("CLEAN specks {}", clean.specks.len());
        for d in &clean.specks {
            println!(
                "CLEAN speck {} at ({:.1}, {:.1})",
                d.stretch, d.at.0, d.at.1
            );
        }
        println!("CLEAN not_merged {}", clean.not_merged.len());
        for n in &clean.not_merged {
            println!(
                "CLEAN not_merged nodes {:?} at ({:.0}, {:.0}): {}",
                n.nodes, n.at.0, n.at.1, n.reason
            );
        }
        println!("CLEAN components_by_step {:?}", clean.components_by_step);
        println!(
            "CLEAN drivable_m before {:.0} after {:.0}",
            clean.drivable_m_before, clean.drivable_m_after
        );
        println!(
            "COMPONENTS {} {}",
            clean.components_before, clean.components_after
        );
    }
    {
        // what every OpenStreetMap bridge is built from (one line each, for a table)
        println!(
            "OSMBRIDGE bridges {} stretches {}",
            bridges.len(),
            bridges.iter().map(|b| b.stretches.len()).sum::<usize>()
        );
        let leads: Vec<f64> = bridges
            .iter()
            .flat_map(|b| [&b.lead.0, &b.lead.1])
            .filter_map(|l| match l {
                naves_core::bridgekind::Lead::Laid { straight, .. } => Some(*straight),
                _ => None,
            })
            .collect();
        let count_of = |f: &dyn Fn(&naves_core::bridgekind::Lead) -> bool| {
            bridges
                .iter()
                .flat_map(|b| [&b.lead.0, &b.lead.1])
                .filter(|l| f(l))
                .count()
        };
        println!(
            "OSMLEADS laid {} (straight min {:.1} max {:.1} m), no room {}, none needed {}, no neighbour {}",
            leads.len(),
            leads.iter().copied().fold(f64::INFINITY, f64::min),
            leads.iter().copied().fold(0.0, f64::max),
            count_of(&|l| matches!(l, naves_core::bridgekind::Lead::NoRoom { .. })),
            count_of(&|l| matches!(l, naves_core::bridgekind::Lead::Straight)),
            count_of(&|l| matches!(l, naves_core::bridgekind::Lead::Beyond(_)))
        );
        println!(
            "OSMLEADS no room with a turn over 5 deg: {}",
            count_of(
                &|l| matches!(l, naves_core::bridgekind::Lead::NoRoom { turn_deg, .. } if *turn_deg > 5.0)
            )
        );
        for b in &bridges {
            if let naves_core::bridgekind::Lead::NoRoom { .. } = b.lead.0 {
                println!(
                    "LEADNOROOM {} start {} at ({:.0}, {:.0})",
                    b.stretch, b.lead.0, b.at.0, b.at.1
                );
            }
            if let naves_core::bridgekind::Lead::NoRoom { .. } = b.lead.1 {
                println!(
                    "LEADNOROOM {} end {} at ({:.0}, {:.0})",
                    b.stretch, b.lead.1, b.at.0, b.at.1
                );
            }
        }
        for b in &bridges {
            let (kind, count, abreast, scale) = match &b.kind {
                naves_core::bridgekind::BridgeKind::Fill => ("fill".to_string(), 0, 0, 0.0),
                naves_core::bridgekind::BridgeKind::Embankment => {
                    ("embankment".to_string(), 0, 0, 0.0)
                }
                naves_core::bridgekind::BridgeKind::Culvert { .. } => {
                    ("culvert".to_string(), 0, 0, 0.0)
                }
                naves_core::bridgekind::BridgeKind::Panels {
                    count,
                    abreast,
                    scale,
                } => ("panels".to_string(), *count, *abreast, *scale),
                naves_core::bridgekind::BridgeKind::Model { model, count }
                | naves_core::bridgekind::BridgeKind::Curve { model, count } => (
                    model
                        .rsplit('\\')
                        .next()
                        .unwrap_or(model)
                        .trim_end_matches(".p3d")
                        .to_string(),
                    *count,
                    1,
                    1.0,
                ),
            };
            let why: Vec<String> = b.fallback.iter().map(ToString::to_string).collect();
            // the row's width against the road's
            let road_w = catalog.pieces(b.family).first().map_or(0.0, |p| p.width);
            let panel_across =
                naves_core::bridgekind::panel_slab(&catalog).map_or(0.0, |p| p.across);
            let row_w = if kind == "panels" {
                f64::from(u32::try_from(abreast).unwrap_or(0)) * scale * panel_across
            } else {
                0.0
            };
            println!(
                "OSMBRIDGEFIT {}\t{}\t{:?}\t{:.2}\t{kind}\t{count}\t{scale:.3}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.0}\t{:.0}\t{}\t{row_w:.2}\t{road_w:.2}\t{:.1}\t{:.2}\t{:.2}\t{}\t{}\t{abreast}",
                b.stretch,
                b.stretches.join("+"),
                b.family,
                b.length,
                b.part_length,
                b.grown.0,
                b.grown.1,
                b.turn_deg.0,
                b.turn_deg.1,
                b.at.0,
                b.at.1,
                why.join("; "),
                b.own_turn_deg,
                b.room.0,
                b.room.1,
                b.room_end.0,
                b.room_end.1,
            );
        }
    }
    if std::env::var("TIME_BEFORE").is_ok() {
        // the placement as it was before dips: the graph with the bridges of OpenStreetMap, once
        let started = Instant::now();
        place_once(&widened, &catalog, &base).expect("place");
        println!(
            "TIMING placement without dips (one round) {:.1} s",
            started.elapsed().as_secs_f64()
        );
    }
    let started = Instant::now();
    let plan = plan_roads_as_built_switched(
        &read,
        project,
        &catalog,
        &base,
        lakes,
        &frame,
        stages,
        &lot_areas,
        switches,
        &|m| {
            eprintln!("{m}");
        },
    )
    .expect("plan");
    let plan_s = started.elapsed().as_secs_f64();
    println!(
        "TIMING placement with dips {plan_s:.1} s ({} rounds)",
        if plan.placed_twice { 2 } else { 1 }
    );
    let graph = plan.graph;
    let (first_round, dips, placed_twice) = (plan.first_round, plan.dips, plan.placed_twice);
    let Placed {
        net,
        junctions,
        side,
        mut profiles,
    } = plan.placed;
    if std::env::var("NO_JUNCTIONS").is_ok() {
        profiles = solve_profiles(&net, &base, &Junctions::default(), &side).expect("solve");
    }
    judging_figures(&graph, &net, &bridges);
    if let Some(report) = net.lots.as_ref() {
        println!("LOT {}", report.summary(&net.clean));
        for line in lot_outcome_lines(report) {
            println!("{line}");
        }
        println!("{}", lot_roads_line(&net.clean));
        for line in lot_relief_lines(report) {
            println!("{line}");
        }
        for line in lot_move_lines(report) {
            println!("{line}");
        }
        for line in lot_flag_lines(report) {
            println!("{line}");
        }
        for entry in &net.clean.lot_access {
            if let Some(step) = entry_step(&net, &profiles, &junctions, &base, report, entry) {
                println!("{}", lot_entry_line(&entry.stretch, step));
            }
        }
        for stretch in &net.clean.lot_through {
            if let Some(largest) = through_gap(&net, &profiles, &base, report, stretch) {
                println!("{}", lot_through_line(stretch, largest));
            }
        }
    }
    let t_place = t0.elapsed();
    let t_profiles = t_place;
    if let Ok(path) = std::env::var("SHIFT_DUMP") {
        dump_strips(&path, &profiles.strips, &net);
        dump_graph(&format!("{path}.graph"), &graph, &net);
        if std::env::var("SHIFT_ONLY").is_ok() {
            return;
        }
    }
    println!(
        "OVERCROSSINGS {} bridges over roads, {} measured",
        naves_core::roadnet::over_crossings(&graph).len(),
        profiles.clearances.len()
    );
    // the deck thickness as the build takes it (`place_once`): none where no bridge model can be measured
    let thickness = |c: &naves_core::roadnet::BridgeOverRoad| {
        naves_core::bridgekind::crossing_thickness(&catalog, c)
    };
    {
        // the same placement with the junctions at the ground, as it was without the clearance
        let plain = naves_core::junctions::find_junctions(&net, &graph, &base);
        let before = solve_profiles(&net, &base, &plain, &side).expect("profiles");
        for c in naves_core::profile::measure_clearances(&net, &before.strips, &graph, &thickness) {
            println!(
                "CLEARANCE_BEFORE at ({:.0}, {:.0}) reached {:.2} m",
                c.at.0, c.at.1, c.reached
            );
        }
    }
    {
        // the height solve once more on the final network with a solver that reports: the same problem as the
        // build's, so the same result
        let reports = std::cell::RefCell::new(Vec::new());
        let solver = |p: &naves_core::qp::Problem| {
            let started = Instant::now();
            let out = naves_core::qp::solve_reported(p);
            let (status, iterations) = match &out {
                Ok((_, r)) => (r.status.clone(), r.iterations),
                Err(e) => (e.to_string(), 0),
            };
            reports.borrow_mut().push((
                p.unknowns,
                p.rows.len(),
                status,
                iterations,
                started.elapsed().as_secs_f64(),
            ));
            out.map(|(x, _)| x)
        };
        let found = naves_core::junctions::find_junctions(&net, &graph, &base);
        let started = Instant::now();
        let again = naves_core::profile::solve_clearing_with(
            &net, &base, &found, &side, &graph, &thickness, &solver,
        )
        .expect("the height solve");
        println!(
            "HEIGHTSOLVE total {:.1} s (model, solve and reading); same profiles as the build's: {}",
            started.elapsed().as_secs_f64(),
            again.0 == profiles
        );
        for (unknowns, rows, status, iterations, seconds) in reports.borrow().iter() {
            println!(
                "HEIGHTSOLVE solve unknowns {unknowns} rows {rows} status {status} iterations {iterations} solve {seconds:.2} s"
            );
        }
        let pairs =
            naves_core::profile::nearby_pairs(&net, &base, &found, &graph).expect("the model");
        println!(
            "HEIGHTSOLVE nearby pairs: close {}, mutually nearest {}, rows {}",
            pairs.close, pairs.mutual, pairs.rows
        );
    }
    // for each bridge over a road: the stretches, and the joints of the chains of both within 60 m of the
    // crossing with the junction that holds them and its height before and after the clearance
    for c in naves_core::roadnet::over_crossings(&graph) {
        let (Some(up), Some(low)) = (graph.stretches.get(c.upper), graph.stretches.get(c.lower))
        else {
            continue;
        };
        println!(
            "XDEBUG crossing ({:.0}, {:.0}) upper {} lower {}",
            c.at.0, c.at.1, up.id, low.id
        );
        let ground = naves_core::junctions::find_junctions(&net, &graph, &base);
        for (role, id) in [("upper", &up.id), ("lower", &low.id)] {
            for (ci, roads) in net.chains.iter().enumerate() {
                if !roads
                    .iter()
                    .any(|r| net.roads[*r].slot.stretch.split('|').any(|p| p == id))
                {
                    continue;
                }
                println!("XDEBUG {role} chain {ci} of {} pieces", roads.len());
                let holds = chain_holds(&net, roads, f64::from(base.cell_m), &junctions, &base);
                let strip = profiles.strips.iter().find(|s| {
                    // a strip repeats a road for each joint the solve added inside one of its pieces
                    let mut own = s.slots.clone();
                    own.dedup();
                    own == *roads
                });
                for (k, (at, hold)) in holds.iter().enumerate() {
                    if (at.0 - c.at.0).hypot(at.1 - c.at.1) > 60.0 {
                        continue;
                    }
                    let height = strip
                        .and_then(|s| s.joints.get(k))
                        .map_or(f64::NAN, |j| j.2);
                    let piece = roads.get(k.saturating_sub(1)).map(|r| {
                        let r = &net.roads[*r];
                        format!("{:?} {}", r.kind, r.slot.stretch)
                    });
                    match hold {
                        Some(h) => println!(
                            "XDEBUG   joint {k} ({:.0}, {:.0}) height {height:.2} held {:?} by junction {} (before {:.2}, after {:.2}, ground {:.2}) {:?}",
                            at.0,
                            at.1,
                            h.rule,
                            h.junction,
                            ground.points.get(h.junction).map_or(f64::NAN, |j| j.height),
                            junctions
                                .points
                                .get(h.junction)
                                .map_or(f64::NAN, |j| j.height),
                            junctions
                                .points
                                .get(h.junction)
                                .map_or(f64::NAN, |j| j.ground),
                            piece
                        ),
                        None => println!(
                            "XDEBUG   joint {k} ({:.0}, {:.0}) height {height:.2} free {:?}",
                            at.0, at.1, piece
                        ),
                    }
                }
            }
        }
    }
    for c in &profiles.clearances {
        println!(
            "CLEARANCE at ({:.0}, {:.0}) reached {:.2} m of {:.1} m",
            c.at.0, c.at.1, c.reached, c.wanted
        );
    }
    crossing_report(&net, &profiles, &graph, &base, &junctions);
    let patches = naves_export::generate::level_patches(&junctions, f64::from(base.cell_m));
    let mut spans = bridge_spans(&net, &profiles.strips, &catalog, &graph);
    // SPANS_OF=<stretch id prefix>: the spans of a bridge next to the placed roads they come from
    if let Ok(list) = std::env::var("SPANS_OF") {
        let matches = |id: &str| list.split(',').any(|p| id.starts_with(p));
        for (n, sp) in spans
            .iter()
            .enumerate()
            .filter(|(_, sp)| matches(&sp.stretch))
        {
            println!(
                "SPANS span {n} ({:.1},{:.1}) -> ({:.1},{:.1}) len {:.2}",
                sp.first.0,
                sp.first.1,
                sp.second.0,
                sp.second.1,
                sp.length()
            );
        }
        for (n, r) in net
            .roads
            .iter()
            .enumerate()
            .filter(|(_, r)| matches(&r.slot.stretch))
        {
            println!(
                "SPANS road {n} {:?} start ({:.1},{:.1}) end ({:.1},{:.1}) origin ({:.1},{:.1})",
                r.kind, r.start.x, r.start.y, r.end.x, r.end.y, r.origin.x, r.origin.y
            );
        }
        for (i, st) in profiles.strips.iter().enumerate() {
            for (k, w) in st.joints.windows(2).enumerate() {
                if st.bridge.get(k).copied().unwrap_or(false)
                    && st
                        .slots
                        .get(k)
                        .and_then(|j| net.roads.get(*j))
                        .is_some_and(|r| matches(&r.slot.stretch))
                {
                    println!(
                        "SPANS strip {i} seg {k} road {} joints ({:.1},{:.1}) -> ({:.1},{:.1})",
                        st.slots[k], w[0].0, w[0].1, w[1].0, w[1].1
                    );
                }
            }
        }
    }
    // the height solve the run measures: the build's per-joint solve and the terrain shaped to it, or its grid
    // solve, which hands back the roads as the solved terrain carries them
    let mut decks: BTreeMap<String, f64> = BTreeMap::new();
    let conformed = match solve {
        Solve::Joints => {
            println!("HEIGHT_SOLVE joints");
            conform_bridges(&base, &profiles.strips, &patches, &spans).expect("conform")
        }
        Solve::Grid => {
            // the lots' ground as the build shapes it before the solve: the patches of the lot surfaces it placed
            let lot_patches = net.lots.as_ref().map_or_else(Vec::new, |report| {
                naves_export::generate::area_patches(&report.surfaces)
            });
            let (grid_conformed, grid_profiles, grid_decks) = grid_solve(
                &base,
                &net,
                &graph,
                &profiles,
                &junctions,
                &lot_patches,
                &spans,
                &catalog,
            );
            profiles = grid_profiles;
            // the grid solve moves the decks: what is read after it reads the solved spans
            spans = bridge_spans(&net, &profiles.strips, &catalog, &graph);
            decks = grid_decks;
            grid_conformed
        }
    };
    let t_conform = t0.elapsed();
    // both solves are judged the same way, from the terrain they built
    judge(
        solve.id(),
        &base,
        &conformed.heightmap,
        &profiles,
        &net,
        &spans,
        &decks,
    );
    ring_report(
        &features,
        &net,
        &junctions,
        &base,
        &conformed.heightmap,
        &frame,
        &catalog,
    );
    let pieces = check_roads_on_terrain(&net, &conformed.heightmap, &base, &side);
    let raw = check_roads_on_terrain(&net, &base, &base, &side);
    let raw_by: BTreeMap<usize, &PieceCheck> = raw.iter().map(|p| (p.slot, p)).collect();
    let cell = f64::from(base.cell_m);

    println!(
        "== map: cell {cell} m, {} pieces checked, {} chains, {} strips",
        pieces.len(),
        net.chains.len(),
        profiles.strips.len()
    );
    println!(
        "gaps {}, joins without junction {}, tunnels omitted {}, grade excesses {}, conflicts {}, capped {}, max cut {:.1} m, max fill {:.1} m",
        net.gaps.len(),
        net.joins_without_junction.len(),
        net.tunnels_omitted.len(),
        profiles.excesses.len(),
        conformed.conflicts.len(),
        conformed.capped.len(),
        conformed.max_cut_m,
        conformed.max_fill_m
    );

    // ---- horizontal alignment
    println!("\n== horizontal: joins between consecutive pieces of a chain");
    let (mut gaps, mut kinks) = (Vec::new(), Vec::new());
    // kinks over 5 degrees between two steps of one bridge, and at the other joins at a bridge
    let (mut between_steps, mut at_bridge_ends) = (0_usize, 0_usize);
    for chain in &net.chains {
        for w in chain.windows(2) {
            let (a, b) = (&net.roads[w[0]], &net.roads[w[1]]);
            let turned = (a.end.heading - b.start.heading).to_degrees().abs() % 360.0;
            let turned = if turned > 180.0 {
                360.0 - turned
            } else {
                turned
            };
            if turned > 5.0 {
                if a.kind == PlacedKind::Bridge
                    && b.kind == PlacedKind::Bridge
                    && a.slot.stretch == b.slot.stretch
                {
                    between_steps += 1;
                } else if a.kind == PlacedKind::Bridge || b.kind == PlacedKind::Bridge {
                    at_bridge_ends += 1;
                }
            }
            gaps.push((a.end.x - b.start.x).hypot(a.end.y - b.start.y));
            let mut d = (a.end.heading - b.start.heading).to_degrees().abs() % 360.0;
            if d > 180.0 {
                d = 360.0 - d;
            }
            kinks.push(d);
        }
    }
    println!(
        "joins {}: gap p50 {:.3} p99 {:.3} max {:.3} m; >0.1 m: {}, >0.5 m: {}",
        gaps.len(),
        pct(&mut gaps, 0.5),
        pct(&mut gaps, 0.99),
        pct(&mut gaps, 1.0),
        gaps.iter().filter(|g| **g > 0.1).count(),
        gaps.iter().filter(|g| **g > 0.5).count()
    );
    {
        // the road_kink findings, worst first, and the position gaps at a bridge
        let mut kinks: Vec<_> = net.kinks.iter().collect();
        kinks.sort_by(|a, b| b.heading_error_deg.total_cmp(&a.heading_error_deg));
        println!(
            "ROADKINKS {} max {:.1} deg",
            kinks.len(),
            kinks.first().map_or(0.0, |k| k.heading_error_deg)
        );
        for k in kinks.iter().take(8) {
            println!(
                "ROADKINKAT {} ({:.0}, {:.0}) {:.1} deg",
                k.stretch, k.at.0, k.at.1, k.heading_error_deg
            );
        }
        let near_bridge = |at: (f64, f64)| {
            bridges
                .iter()
                .any(|b| (b.at.0 - at.0).hypot(b.at.1 - at.1) <= b.length / 2.0 + 30.0)
        };
        let mut big: Vec<_> = net.gaps.iter().filter(|g| near_bridge(g.at)).collect();
        big.sort_by(|a, b| b.gap_m.total_cmp(&a.gap_m));
        println!("BRIDGEGAPS {}", big.len());
        for g in big.iter().take(8) {
            println!(
                "BRIDGEGAPAT {} ({:.0}, {:.0}) gap {:.2} m heading {:.1} deg",
                g.stretch, g.at.0, g.at.1, g.gap_m, g.heading_error_deg
            );
        }
    }
    println!(
        "kinks over 5 deg: between steps of one bridge {between_steps}, at a bridge's end {at_bridge_ends}"
    );
    println!(
        "heading kink p50 {:.2} p99 {:.2} max {:.1} deg; >1 deg: {}, >5 deg: {}",
        pct(&mut kinks, 0.5),
        pct(&mut kinks, 0.99),
        pct(&mut kinks, 1.0),
        kinks.iter().filter(|g| **g > 1.0).count(),
        kinks.iter().filter(|g| **g > 5.0).count()
    );
    let mut gap_sizes: Vec<f64> = net.gaps.iter().map(|g| g.gap_m).collect();
    println!(
        "stretch end gaps (RoadGap): {} p50 {:.1} p90 {:.1} max {:.1} m",
        gap_sizes.len(),
        pct(&mut gap_sizes, 0.5),
        pct(&mut gap_sizes, 0.9),
        pct(&mut gap_sizes, 1.0)
    );
    // tight arcs: model names carry "<angle> <radius>"
    let mut tight: BTreeMap<(String, String), (usize, f64)> = BTreeMap::new();
    for r in net.roads.iter().filter(|r| r.kind == PlacedKind::Piece) {
        let name = r
            .model
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .trim_end_matches(".p3d");
        let radius = name
            .rsplit(' ')
            .next()
            .filter(|_| name.contains(' '))
            .unwrap_or("straight");
        let e = tight
            .entry((format!("{:?}", r.family), radius.to_string()))
            .or_insert((0, 0.0));
        e.0 += 1;
        e.1 += (r.end.x - r.start.x).hypot(r.end.y - r.start.y);
    }
    println!("pieces by family and radius (count, km):");
    for ((fam, radius), (n, m)) in &tight {
        println!("  {fam:5} r={radius:8} {n:6} {:.2} km", m / 1000.0);
    }

    // ---- states
    println!("\n== drive states (drivable pieces), km");
    let drivable: Vec<&PieceCheck> = pieces
        .iter()
        .filter(|p| net.roads[p.slot].drivable)
        .collect();
    let total: f64 = drivable.iter().map(|p| len(p)).sum();
    let mut by_state: BTreeMap<String, f64> = BTreeMap::new();
    for p in &drivable {
        *by_state.entry(format!("{:?}", p.state)).or_default() += len(p);
    }
    println!("total {:.1} km: {by_state:.1?}", total / 1000.0);
    let hard = |p: &PieceCheck| drive_grade(p.family);
    let (mut only_grade, mut only_fall, mut both) = (0.0, 0.0, 0.0);
    for p in drivable
        .iter()
        .filter(|p| p.state == DriveState::NotDrivable)
    {
        match (p.grade > hard(p), p.cross_fall > CROSS_FALL_LIMIT) {
            (true, true) => both += len(p),
            (true, false) => only_grade += len(p),
            _ => only_fall += len(p),
        }
    }
    println!(
        "not drivable because: grade only {:.2} km, cross fall only {:.2} km, both {:.2} km",
        only_grade / 1000.0,
        only_fall / 1000.0,
        both / 1000.0
    );
    for limit in [0.05, 0.08, 0.10, 0.15, 0.20, 0.30, 0.50] {
        let km: f64 = drivable
            .iter()
            .filter(|p| p.cross_fall > limit)
            .map(|p| len(p))
            .sum();
        println!(
            "  cross fall > {:>2.0} %: {:.2} km",
            limit * 100.0,
            km / 1000.0
        );
    }
    for limit in [0.08, 0.12, 0.15, 0.20, 0.25, 0.30, 0.35, 0.50] {
        let km: f64 = drivable
            .iter()
            .filter(|p| p.grade > limit)
            .map(|p| len(p))
            .sum();
        let raw_km: f64 = drivable
            .iter()
            .filter(|p| raw_by.get(&p.slot).is_some_and(|r| r.grade > limit))
            .map(|p| len(p))
            .sum();
        println!(
            "  grade > {:>2.0} %: {:.2} km (on the unshaped terrain: {:.2} km)",
            limit * 100.0,
            km / 1000.0,
            raw_km / 1000.0
        );
    }
    for limit in [0.15, 0.3, 0.5, 1.0, 2.0, 5.0] {
        let n = pieces.iter().filter(|p| p.miss_m > limit).count();
        let raw_n = raw.iter().filter(|p| p.miss_m > limit).count();
        println!("  miss > {limit:.2} m: {n} pieces (unshaped terrain: {raw_n})");
    }
    println!(
        "by family: km, km steep (over aim), km over hard grade, km cross fall > 5 %, p50/p95 raw terrain side slope"
    );
    let mut fams: BTreeMap<String, Vec<&PieceCheck>> = BTreeMap::new();
    for p in &drivable {
        fams.entry(format!("{:?}", p.family)).or_default().push(p);
    }
    for (fam, list) in &fams {
        let km = |f: &dyn Fn(&PieceCheck) -> bool| {
            list.iter().filter(|p| f(p)).map(|p| len(p)).sum::<f64>() / 1000.0
        };
        let mut side: Vec<f64> = list
            .iter()
            .filter_map(|p| raw_by.get(&p.slot).map(|r| r.cross_fall))
            .collect();
        println!(
            "  {fam:5} {:6.1} {:6.2} {:6.2} {:6.2}   {:.2}/{:.2}",
            km(&|_| true),
            km(&|p| p.grade > grade_aim(p.family)),
            km(&|p| p.grade > hard(p)),
            km(&|p| p.cross_fall > 0.05),
            pct(&mut side, 0.5),
            pct(&mut side, 0.95)
        );
    }

    // ---- causes: geometry around each piece
    let mut segs: Vec<Seg> = Vec::new();
    let mut slot_seg: BTreeMap<usize, usize> = BTreeMap::new();
    for (si, strip) in profiles.strips.iter().enumerate() {
        let mut along = 0.0;
        for (i, w) in strip.joints.windows(2).enumerate() {
            if let Some(slot) = strip.slots.get(i) {
                slot_seg.insert(*slot, segs.len());
            }
            segs.push(Seg {
                strip: si,
                index: i,
                along,
                a: w[0],
                b: w[1],
                bridge: strip.bridge.get(i).copied().unwrap_or(false),
            });
            along += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        }
    }
    let strip_len: Vec<f64> = profiles
        .strips
        .iter()
        .map(|st| {
            st.joints
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                .sum()
        })
        .collect();
    let mut relation: BTreeMap<&'static str, Stat> = BTreeMap::new();
    let bucket = |v: f64| (v / 64.0).floor() as i64;
    let mut grid: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, s) in segs.iter().enumerate() {
        grid.entry((bucket((s.a.0 + s.b.0) / 2.0), bucket((s.a.1 + s.b.1) / 2.0)))
            .or_default()
            .push(i);
    }
    let strips: &[RoadStrip] = &profiles.strips;
    let hm: &Heightmap = &conformed.heightmap;

    let mut causes: BTreeMap<&'static str, Stat> = BTreeMap::new();
    let mut fall_causes: BTreeMap<&'static str, Stat> = BTreeMap::new();
    let mut examples: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut plan_vs_measured = Vec::new();
    let mut centre_shift = Vec::new();
    let (mut self_pairs, mut self_dh) = (0usize, Vec::new());
    let (mut all_m, mut near_other_m, mut near_other_diff_m, mut near_self_m) =
        (0.0, 0.0, 0.0, 0.0);
    let (mut leg_pairs, mut leg_short, mut leg_need) = (0usize, 0usize, Vec::new());
    for p in &pieces {
        let Some(&own) = slot_seg.get(&p.slot) else {
            continue;
        };
        let s = &segs[own];
        let length = len(p);
        let planned = (s.b.2 - s.a.2).abs() / length.max(0.5);
        plan_vs_measured.push(p.grade - planned);
        let mid = ((s.a.0 + s.b.0) / 2.0, (s.a.1 + s.b.1) / 2.0);
        let mid_h = (s.a.2 + s.b.2) / 2.0;
        centre_shift.push(mid_h - f64::from(base.sample(mid.0, mid.1).height));
        // nearest other road / other part of the own road, edge to edge
        let (mut other, mut own_far): (Option<(f64, f64)>, Option<(f64, f64)>) = (None, None);
        let (mut other_end, mut other_cos) = (f64::MAX, 0.0_f64);
        for gx in bucket(mid.0) - 1..=bucket(mid.0) + 1 {
            for gy in bucket(mid.1) - 1..=bucket(mid.1) + 1 {
                for &j in grid.get(&(gx, gy)).map_or(&[][..], Vec::as_slice) {
                    let o = &segs[j];
                    if j == own || o.bridge {
                        continue;
                    }
                    // sample the own piece at 5 points
                    for k in 0..=4 {
                        let t = f64::from(k) / 4.0;
                        let q = (s.a.0 + t * (s.b.0 - s.a.0), s.a.1 + t * (s.b.1 - s.a.1));
                        let qh = s.a.2 + t * (s.b.2 - s.a.2);
                        let (d, u) = seg_dist(q, (o.a.0, o.a.1), (o.b.0, o.b.1));
                        let oh = o.a.2 + u * (o.b.2 - o.a.2);
                        let clear = d - strips[s.strip].half_width - strips[o.strip].half_width;
                        let dh = (qh - oh).abs();
                        if o.strip == s.strip {
                            let run = (o.along + u * (o.b.0 - o.a.0).hypot(o.b.1 - o.a.1)
                                - (s.along + t * length))
                                .abs();
                            if run <= 1.4 * d + 3.0 || o.index.abs_diff(s.index) <= 1 {
                                continue;
                            }
                            if own_far.is_none_or(|(c, _)| clear < c) {
                                own_far = Some((clear, dh));
                            }
                        } else if other.is_none_or(|(c, _)| clear < c) {
                            other = Some((clear, dh));
                            let o_at = o.along + u * (o.b.0 - o.a.0).hypot(o.b.1 - o.a.1);
                            let s_at = s.along + t * length;
                            let ends = |at: f64, strip: usize| at.min(strip_len[strip] - at);
                            other_end = ends(o_at, o.strip).min(ends(s_at, s.strip));
                            // angle between the two roads
                            let (ax, ay) = (s.b.0 - s.a.0, s.b.1 - s.a.1);
                            let (bx, by) = (o.b.0 - o.a.0, o.b.1 - o.a.1);
                            other_cos = ((ax * bx + ay * by)
                                / (ax.hypot(ay) * bx.hypot(by)).max(1e-9))
                            .abs();
                        }
                    }
                }
            }
        }
        let margin = 3.0 * cell;
        if net.roads[p.slot].drivable {
            all_m += length;
            if other.is_some_and(|(c, _)| c < margin) {
                near_other_m += length;
            }
            if other.is_some_and(|(c, dh)| c < margin && dh > 0.1) {
                near_other_diff_m += length;
            }
            if own_far.is_some_and(|(c, _)| c < margin) {
                near_self_m += length;
            }
        }
        if let Some((c, dh)) = own_far {
            // what the ground between two legs can take: nothing within 3 cells, then the step a cell holds
            let room = if c < margin {
                0.1
            } else {
                (c - margin + cell).max(0.0) * FILL_SLOPE_MAX + 0.1
            };
            if c < 60.0 {
                leg_pairs += 1;
                if dh > room {
                    leg_short += 1;
                    leg_need.push(dh - room);
                }
            }
        }
        if let Some((_, dh)) = own_far.filter(|(c, _)| *c < margin) {
            self_pairs += 1;
            self_dh.push(dh);
        }
        // how far the terrain under the piece's core is from its own profile
        let hw = p.width / 2.0;
        let mut core_off = 0.0_f64;
        for k in 0..=8 {
            let t = f64::from(k) / 8.0;
            let h = s.a.2 + t * (s.b.2 - s.a.2);
            let c = (s.a.0 + t * (s.b.0 - s.a.0), s.a.1 + t * (s.b.1 - s.a.1));
            let (nx, ny) = ((s.b.1 - s.a.1) / length, -(s.b.0 - s.a.0) / length);
            for side in [-1.0, 0.0, 1.0] {
                let q = (c.0 + nx * hw * side, c.1 + ny * hw * side);
                core_off = core_off.max((f64::from(hm.sample(q.0, q.1).height) - h).abs());
            }
        }
        let bad_fall = p.cross_fall > 0.05;
        let bad_miss = p.miss_m > 0.15;
        if !(bad_fall || bad_miss) {
            continue;
        }
        let junction_near = (s.index.saturating_sub(1)..=s.index + 1)
            .any(|i| strips[s.strip].junction.get(i).copied().unwrap_or(false));
        let near_other = other.filter(|(c, _)| *c < margin);
        let near_self = own_far.filter(|(c, _)| *c < margin);
        let model = net.roads[p.slot].model.rsplit('\\').next().unwrap_or("");
        let tight_arc = model.ends_with(" 10.p3d") || model.ends_with(" 25.p3d");
        let cause = match (near_other, near_self) {
            (Some((c, dh)), _) if dh > 0.1 && c < 0.0 => "other road overlaps, different height",
            (Some((_, dh)), _) if dh > 0.1 => "other road within 3 cells, different height",
            (_, Some((_, dh))) if dh > 0.1 => "own road doubling back (hairpin), different height",
            (Some((c, _)), _) if c < 0.0 => "other road overlaps, same height there",
            (Some(_), _) => "other road within 3 cells, same height there",
            (_, Some(_)) => "own road doubling back, same height",
            _ if junction_near => "alone, at a junction piece",
            _ if tight_arc => "alone, arc of radius 10 or 25 m",
            _ if core_off > 0.05 => "alone, terrain not on the profile",
            _ => "alone, terrain on the profile",
        };
        if near_other.is_some() && bad_fall {
            let kind = match (other_end < 30.0, other_cos > 0.87) {
                (true, _) => "within 30 m of an end of one of the two roads (a meeting)",
                (false, true) => "far from any end, roads parallel within 30 deg",
                (false, false) => "far from any end, roads at an angle (crossing or passing)",
            };
            let e = relation.entry(kind).or_default();
            e.n += 1;
            e.m += length;
        }
        for (flag, map) in [(true, &mut causes), (bad_fall, &mut fall_causes)] {
            if flag {
                let e = map.entry(cause).or_default();
                e.n += 1;
                e.m += length;
            }
        }
        let list = examples.entry(cause).or_default();
        if list.len() < 6 {
            list.push(format!(
                "    {:?} {:?} ({:.0},{:.0})-({:.0},{:.0}) len {:.1} planned grade {:.3} measured {:.3} fall {:.3} miss {:.2} core_off {:.2} other {:?} self {:?} model {}",
                p.family, net.roads[p.slot].kind, p.start.0, p.start.1, p.end.0, p.end.1, length, planned, p.grade, p.cross_fall, p.miss_m, core_off,
                other.map(|(c, d)| (format!("{c:.1}"), format!("{d:.2}"))), own_far.map(|(c, d)| (format!("{c:.1}"), format!("{d:.2}"))),
                net.roads[p.slot].model.rsplit('\\').next().unwrap_or("")
            ));
        }
    }
    println!("\n== causes of pieces with cross fall > 5 % or miss > 0.15 m (count, km)");
    for (cause, s) in &causes {
        let f = fall_causes.get(cause).copied().unwrap_or_default();
        println!(
            "  {cause:55} {:5} {:6.2} km   (cross fall: {:5} {:6.2} km)",
            s.n,
            s.m / 1000.0,
            f.n,
            f.m / 1000.0
        );
    }
    for (cause, list) in &examples {
        println!("  examples: {cause}");
        for l in list {
            println!("{l}");
        }
    }
    println!("cross fall > 5 % next to another road, by how the two roads relate:");
    for (k, v) in &relation {
        println!("  {k:62} {:5} {:6.2} km", v.n, v.m / 1000.0);
    }
    println!(
        "pieces within 3 cells of another part of their own road: {self_pairs}; height difference there p50 {:.2} p90 {:.2} max {:.2} m",
        pct(&mut self_dh, 0.5),
        pct(&mut self_dh, 0.9),
        pct(&mut self_dh, 1.0)
    );

    println!(
        "drivable road with another road within 3 cells of its edge: {:.1} of {:.1} km ({:.1} km at a different height); with another part of itself: {:.1} km",
        near_other_m / 1000.0,
        all_m / 1000.0,
        near_other_diff_m / 1000.0,
        near_self_m / 1000.0
    );
    println!(
        "pieces with another part of their own road within 60 m: {leg_pairs}; of these with more height difference than flat margins plus a 34 deg slope allow: {leg_short} (short by p50 {:.1} p90 {:.1} m)",
        pct(&mut leg_need, 0.5),
        pct(&mut leg_need, 0.9)
    );

    // ---- junctions: level along their length
    let (mut jn, mut before_over, mut jcurv) = (0usize, 0usize, Vec::new());
    for strip in strips {
        let Some(fam) = strip.slots.first().map(|s| net.roads[*s].family) else {
            continue;
        };
        let g: Vec<(f64, f64)> = strip
            .joints
            .windows(2)
            .map(|w| {
                let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1).max(0.5);
                ((w[1].2 - w[0].2) / l, l)
            })
            .collect();
        for i in 0..g.len() {
            if !strip.junction.get(i).copied().unwrap_or(false) {
                continue;
            }
            jn += 1;
            for n in [i.checked_sub(1), Some(i + 1)].into_iter().flatten() {
                let Some(&(grade, l)) = g.get(n) else {
                    continue;
                };
                if strip.junction.get(n).copied().unwrap_or(false)
                    || strip.bridge.get(n).copied().unwrap_or(false)
                {
                    continue;
                }
                if grade.abs() > grade_aim(fam) + 1e-6 {
                    before_over += 1;
                }
                jcurv.push((grade - g[i].0).abs() / ((l + g[i].1) / 2.0) * 100.0);
            }
        }
    }
    println!(
        "\n== junctions: {jn} junction pieces; neighbouring pieces planned over the family's aim: {before_over}; grade change into the junction p50 {:.2} p90 {:.2} max {:.2} %/m",
        pct(&mut jcurv, 0.5),
        pct(&mut jcurv, 0.9),
        pct(&mut jcurv, 1.0)
    );

    // ---- is the real road steeper than the aim? terrain grade over 200 m of road
    println!("\n== terrain under the road over 200 m windows against the family's aim");
    let mut long: BTreeMap<String, (f64, f64, f64, f64)> = BTreeMap::new();
    for strip in strips {
        let Some(fam) = strip.slots.first().map(|s| net.roads[*s].family) else {
            continue;
        };
        let mut along = vec![0.0];
        for w in strip.joints.windows(2) {
            along.push(along.last().unwrap() + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
        }
        let ground: Vec<f64> = strip
            .joints
            .iter()
            .map(|j| f64::from(base.sample(j.0, j.1).height))
            .collect();
        let e = long.entry(format!("{fam:?}")).or_default();
        let mut j = 0;
        for i in 0..along.len().saturating_sub(1) {
            while j + 1 < along.len() && along[j] - along[i] < 200.0 {
                j += 1;
            }
            let run = along[j] - along[i];
            if run < 150.0 {
                break;
            }
            let l = along[i + 1] - along[i];
            let grade = (ground[j] - ground[i]).abs() / run;
            e.0 += l;
            if grade > grade_aim(fam) {
                e.1 += l;
            }
            if grade > 1.25 * grade_aim(fam) {
                e.2 += l;
            }
            if (strip.joints[i].2 - ground[i]).abs() > 5.0 {
                e.3 += l;
            }
        }
    }
    for (fam, (all, over, far_over, off)) in &long {
        println!(
            "  {fam:5} {:6.1} km in windows; terrain over the aim {:5.1} km, over 1.25 x aim {:5.1} km; profile more than 5 m off the terrain {:5.1} km",
            all / 1000.0,
            over / 1000.0,
            far_over / 1000.0,
            off / 1000.0
        );
    }

    // ---- why the profile leaves the terrain
    let (mut rough_all, mut off_n, mut off_limit, mut off_rough, mut off_both) =
        (Vec::new(), 0usize, 0usize, 0usize, 0usize);
    for strip in strips {
        let Some(fam) = strip.slots.first().map(|s| net.roads[*s].family) else {
            continue;
        };
        let mut along = vec![0.0];
        for w in strip.joints.windows(2) {
            along.push(along.last().unwrap() + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
        }
        let ground: Vec<f64> = strip
            .joints
            .iter()
            .map(|j| f64::from(base.sample(j.0, j.1).height))
            .collect();
        for i in 0..ground.len() {
            // the ground against a straight line fitted through the ground 50 m either side
            let near: Vec<usize> = (0..ground.len())
                .filter(|&k| (along[k] - along[i]).abs() <= 50.0)
                .collect();
            if near.len() < 4 {
                continue;
            }
            let n = near.len() as f64;
            let (mx, my) = (
                near.iter().map(|&k| along[k]).sum::<f64>() / n,
                near.iter().map(|&k| ground[k]).sum::<f64>() / n,
            );
            let sxx: f64 = near.iter().map(|&k| (along[k] - mx).powi(2)).sum();
            let sxy: f64 = near
                .iter()
                .map(|&k| (along[k] - mx) * (ground[k] - my))
                .sum();
            let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
            let rough = (ground[i] - (my + slope * (along[i] - mx))).abs();
            rough_all.push(rough);
            if (strip.joints[i].2 - ground[i]).abs() > 5.0 {
                off_n += 1;
                let grade_at = |k: usize| {
                    strip.joints.get(k + 1).map_or(0.0, |b| {
                        ((b.2 - strip.joints[k].2) / (along[k + 1] - along[k]).max(0.5)).abs()
                    })
                };
                let at_limit = grade_at(i) >= 0.95 * grade_aim(fam)
                    || (i > 0 && grade_at(i - 1) >= 0.95 * grade_aim(fam))
                    || slope.abs() > grade_aim(fam);
                match (at_limit, rough > 2.5) {
                    (true, true) => off_both += 1,
                    (true, false) => off_limit += 1,
                    (false, true) => off_rough += 1,
                    _ => {}
                }
            }
        }
    }
    println!("\n== why the profile leaves the terrain");
    println!(
        "ground under the joints against a straight line through the ground 50 m either side: p50 {:.2} p90 {:.2} p99 {:.2} m",
        pct(&mut rough_all.clone(), 0.5),
        pct(&mut rough_all.clone(), 0.9),
        pct(&mut rough_all, 0.99)
    );
    println!(
        "joints more than 5 m off the ground: {off_n}; at the grade limit {off_limit}, ground rough (> 2.5 m off the line) {off_rough}, both {off_both}, neither {}",
        off_n - off_limit - off_rough - off_both
    );

    // ---- profile
    println!("\n== profile");
    println!(
        "measured grade minus planned grade: p50 {:.3} p95 {:.3} p99 {:.3} max {:.3}",
        pct(&mut plan_vs_measured, 0.5),
        pct(&mut plan_vs_measured, 0.95),
        pct(&mut plan_vs_measured, 0.99),
        pct(&mut plan_vs_measured, 1.0)
    );
    let mut up: Vec<f64> = centre_shift.iter().map(|v| v.abs()).collect();
    println!(
        "profile above/below the unshaped terrain at piece centres: |p50| {:.2} |p90| {:.2} |p99| {:.2} max {:.2} m; fill p99 {:.2}, cut p99 {:.2}",
        pct(&mut up, 0.5),
        pct(&mut up, 0.9),
        pct(&mut up, 0.99),
        pct(&mut up, 1.0),
        pct(&mut centre_shift.clone(), 0.99),
        -pct(&mut centre_shift.clone(), 0.01)
    );
    // vertical curvature: change of grade per metre between neighbouring segments
    let mut curv: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut planned_over: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for strip in strips {
        let fam = strip.slots.first().map(|s| net.roads[*s].family);
        let Some(fam) = fam else { continue };
        let g: Vec<(f64, f64)> = strip
            .joints
            .windows(2)
            .map(|w| {
                let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1).max(0.5);
                ((w[1].2 - w[0].2) / l, l)
            })
            .collect();
        let e = planned_over.entry(format!("{fam:?}")).or_default();
        for (grade, l) in &g {
            e.1 += l;
            if grade.abs() > grade_aim(fam) + 1e-6 {
                e.0 += l;
            }
        }
        for w in g.windows(2) {
            let run = (w[0].1 + w[1].1) / 2.0;
            curv.entry(format!("{fam:?}"))
                .or_default()
                .push((w[1].0 - w[0].0).abs() / run * 100.0);
        }
    }
    println!(
        "planned profile over the family's aim: {:?}",
        planned_over
            .iter()
            .map(|(k, v)| (
                k.clone(),
                format!("{:.2} of {:.1} km", v.0 / 1000.0, v.1 / 1000.0)
            ))
            .collect::<Vec<_>>()
    );
    println!("vertical curvature of the planned profile, % grade change per metre (K = 1/that):");
    for (fam, list) in &mut curv {
        let n1 = list.iter().filter(|v| **v > 0.5).count();
        let n2 = list.iter().filter(|v| **v > 1.0).count();
        println!(
            "  {fam:5} joints {:6} p50 {:.3} p95 {:.3} p99 {:.3} max {:.3};  > 0.5 %/m: {n1}, > 1 %/m: {n2}",
            list.len(),
            pct(list, 0.5),
            pct(list, 0.95),
            pct(list, 0.99),
            pct(list, 1.0)
        );
    }

    // ---- earthworks against how steep the hillside is
    println!(
        "\n== earthworks by raw side slope of the hillside under the piece (count; cross fall > 5 %; miss > 0.15; grade over hard)"
    );
    let bands = [0.0, 0.1, 0.2, 0.3, 0.45, 0.667, 1.0, 9.0];
    for w in bands.windows(2) {
        let list: Vec<&&PieceCheck> = drivable
            .iter()
            .filter(|p| {
                raw_by
                    .get(&p.slot)
                    .is_some_and(|r| r.cross_fall >= w[0] && r.cross_fall < w[1])
            })
            .collect();
        println!(
            "  side slope {:>3.0}-{:<3.0} %: {:6} pieces {:6.1} km; {:5} ; {:5} ; {:5}",
            w[0] * 100.0,
            w[1] * 100.0,
            list.len(),
            list.iter().map(|p| len(p)).sum::<f64>() / 1000.0,
            list.iter().filter(|p| p.cross_fall > 0.05).count(),
            list.iter().filter(|p| p.miss_m > 0.15).count(),
            list.iter().filter(|p| p.grade > hard(p)).count()
        );
    }
    let changed = conformed
        .heightmap
        .h
        .iter()
        .zip(&base.h)
        .filter(|(a, b)| (**a - **b).abs() > 0.01)
        .count();
    let big = conformed
        .heightmap
        .h
        .iter()
        .zip(&base.h)
        .filter(|(a, b)| (**a - **b).abs() > 5.0)
        .count();
    println!(
        "vertices changed: {changed} of {} ({:.1} %), by more than 5 m: {big}",
        base.h.len(),
        100.0 * changed as f64 / base.h.len() as f64
    );
    let mut capped_slope: Vec<f64> = conformed
        .capped
        .iter()
        .map(|c| f64::from(base.sample(c.0, c.1).slope_deg()))
        .collect();
    println!(
        "capped earthworks: {} vertices; base slope there p10 {:.0} p50 {:.0} p90 {:.0} deg",
        capped_slope.len(),
        pct(&mut capped_slope, 0.1),
        pct(&mut capped_slope, 0.5),
        pct(&mut capped_slope, 0.9)
    );
    let mut conf: Vec<f64> = conformed
        .conflicts
        .iter()
        .map(|c| c.height_difference_m)
        .collect();
    println!(
        "conflicts: {} p50 {:.1} p90 {:.1} max {:.1} m",
        conf.len(),
        pct(&mut conf, 0.5),
        pct(&mut conf, 0.9),
        pct(&mut conf, 1.0)
    );
    let mut ex: Vec<f64> = profiles
        .excesses
        .iter()
        .filter(|e| e.kind == naves_core::profile::GradeExcessKind::Grade)
        .map(|e| e.grade.abs())
        .collect();
    println!(
        "grade excesses (grade, not change): {} p50 {:.2} p90 {:.2} max {:.2}",
        ex.len(),
        pct(&mut ex, 0.5),
        pct(&mut ex, 0.9),
        pct(&mut ex, 1.0)
    );

    // =====================================================================================================
    // Additions of the grid-size measurement: violations, causes of misses, cut and fill, extremes, cost.
    // =====================================================================================================
    println!(
        "\n#### SECTION: violations as the build counts them (size {})",
        base.size
    );
    println!(
        "TIMING open DEM {:.1} s, heightmap {:.1} s, read OSM+catalog {:.1} s, placement {:.1} s, profiles {:.1} s, conform {:.1} s (cumulative at the end of the profiles: {:.1} s)",
        t_dem.as_secs_f64(),
        t_base.as_secs_f64() - t_dem.as_secs_f64(),
        t_read.as_secs_f64() - t_base.as_secs_f64(),
        t_place.as_secs_f64() - t_read.as_secs_f64(),
        t_profiles.as_secs_f64() - t_place.as_secs_f64(),
        t_conform.as_secs_f64() - t_profiles.as_secs_f64(),
        t_profiles.as_secs_f64()
    );
    let water = lakes;
    let steep_paths = check_walkable(&features, hm);
    let violations = check_roads(
        &net,
        &profiles,
        &junctions,
        &conformed,
        &pieces,
        &steep_paths,
        &[],
        water,
        &frame,
        &dips,
    );
    println!("violations total {}", violations.len());
    if let Some(report) = net.lots.as_ref() {
        let mut all = violations.clone();
        all.extend(lot_violations(report, &net.clean));
        for line in lot_near_lines(report, &all) {
            println!("{line}");
        }
    }
    for e in bridge_end_steps(&net, &profiles, &junctions) {
        println!(
            "ENDSTEP {} end {} {:+.2} m {} at ({:.1}, {:.1})",
            e.stretch, e.end, e.step, e.what, e.at.0, e.at.1
        );
    }
    // ENDJOINT: for every deck end, the deck, the strip joint beyond it, and the junction that names the bridge
    for (index, strip) in profiles.strips.iter().enumerate() {
        let segments = strip.joints.len().saturating_sub(1);
        let is_deck = |i: usize| strip.bridge.get(i).copied().unwrap_or(false);
        let mut i = 0;
        while i < segments {
            if !is_deck(i) {
                i += 1;
                continue;
            }
            let first = i;
            while i < segments && is_deck(i) {
                i += 1;
            }
            let ids: Vec<String> = (first..i)
                .filter_map(|k| strip.slots.get(k))
                .filter_map(|s| net.roads.get(*s))
                .flat_map(|r| {
                    r.slot
                        .stretch
                        .split('|')
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .collect();
            let (Some(start), Some(finish)) = (strip.joints.get(first), strip.joints.get(i)) else {
                continue;
            };
            for (end, joint, port, beyond) in [
                (0, first, start, first.checked_sub(1)),
                (1, i, finish, Some(i + 1)),
            ] {
                let far = beyond.and_then(|b| strip.joints.get(b));
                let far_text = far.map_or_else(
                    || "none".to_string(),
                    |f| {
                        format!(
                            "h {:.2} at ({:.1}, {:.1}) gap {:.2} m",
                            f.2,
                            f.0,
                            f.1,
                            (f.0 - port.0).hypot(f.1 - port.1)
                        )
                    },
                );
                let mut near: Vec<_> = junctions
                    .points
                    .iter()
                    .filter(|j| ids.iter().any(|id| j.stretches.contains(id)))
                    .map(|j| (j, (j.at.0 - port.0).hypot(j.at.1 - port.1)))
                    .collect();
                near.sort_by(|a, b| a.1.total_cmp(&b.1));
                let chain_end = joint == 0 || joint + 1 == strip.joints.len();
                let jtext = near.first().map_or_else(
                    || "no junction".to_string(),
                    |(j, d)| {
                        let t = if *d > 0.0 {
                            (j.patch_m / d).min(1.0)
                        } else {
                            0.0
                        };
                        let edge = (
                            j.at.0 + (port.0 - j.at.0) * t,
                            j.at.1 + (port.1 - j.at.1) * t,
                        );
                        format!(
                            "junction ({:.0}, {:.0}) d {:.1} patch {:.1} h_port {:.2} h_edge {:.2} height {:.2} ground {:.2}",
                            j.at.0,
                            j.at.1,
                            d,
                            j.patch_m,
                            j.height_at((port.0, port.1)),
                            j.height_at(edge),
                            j.height,
                            j.ground
                        )
                    },
                );
                println!(
                    "ENDJOINT {} strip {} end {} chain_end {} deck {:.2} at ({:.1}, {:.1}); beyond {}; {}",
                    ids.first().map_or("?", String::as_str),
                    index,
                    end,
                    chain_end,
                    port.2,
                    port.0,
                    port.1,
                    far_text,
                    jtext
                );
            }
        }
    }
    {
        // dips of the first placement by what was decided, and those of the final one
        let describe = |label: &str,
                        graph: &naves_core::roadnet::RoadGraph,
                        list: &[(naves_core::dips::Dip, DipAction)]| {
            println!("DIPS {label}: {} found", list.len());
            for (dip, _) in list.iter().filter(|(_, a)| *a == DipAction::Bridge) {
                println!(
                    "DIPBRIDGE {label} at ({:.0}, {:.0}) stretch {} {:.0} to {:.0} m depth {:.1} m{}",
                    dip.at.0,
                    dip.at.1,
                    graph
                        .stretches
                        .get(dip.stretch)
                        .map_or("?", |s| s.id.as_str()),
                    dip.from_m,
                    dip.to_m,
                    dip.depth_m,
                    if dip.over_water { " over water" } else { "" }
                );
            }
            for action in [DipAction::Bridge, DipAction::Fill, DipAction::Report] {
                let mut by_family: BTreeMap<String, Vec<&naves_core::dips::Dip>> = BTreeMap::new();
                for (dip, _) in list.iter().filter(|(_, a)| *a == action) {
                    let family = graph
                        .stretches
                        .get(dip.stretch)
                        .map_or("?".to_string(), |s| format!("{:?}", s.family));
                    by_family.entry(family).or_default().push(dip);
                }
                let all: Vec<&naves_core::dips::Dip> =
                    by_family.values().flatten().copied().collect();
                println!(
                    "DIPS {label} {action:?}: {} ({} over water)",
                    all.len(),
                    all.iter().filter(|d| d.over_water).count()
                );
                for (family, dips) in &by_family {
                    println!("DIPS {label} {action:?} {family}: {}", dips.len());
                }
                if !all.is_empty() {
                    let mut length: Vec<f64> = all.iter().map(|d| d.to_m - d.from_m).collect();
                    let mut depth: Vec<f64> = all.iter().map(|d| d.depth_m).collect();
                    for (what, v) in [("length", &mut length), ("depth", &mut depth)] {
                        println!(
                            "DIPS {label} {action:?} {what} min/p50/p90/max {:.1} {:.1} {:.1} {:.1} m",
                            pct(v, 0.0),
                            pct(v, 0.5),
                            pct(v, 0.9),
                            pct(v, 1.0)
                        );
                    }
                }
            }
        };
        describe("first placement", &widened, &first_round);
        describe("final placement", &graph, &dips);
        println!("DIPS placed twice: {placed_twice}");
        for v in violations.iter().filter(|v| v.rule == Rule::RoadOverWater) {
            println!(
                "DIPS road_over_water at ({:.0}, {:.0}): {}",
                v.at.0, v.at.1, v.message
            );
        }
    }
    {
        // bridge objects: by model, scale distribution, width warnings, wooden against paved by family
        let mut by_model: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        let mut by_family: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        let mut scales: BTreeMap<String, usize> = BTreeMap::new();
        for r in net.roads.iter().filter(|r| r.kind == PlacedKind::Bridge) {
            let scaled = r.scale > 1.0 + 1e-9;
            let e = by_model.entry(r.model.clone()).or_default();
            e.0 += 1;
            e.1 += usize::from(scaled);
            let f = by_family.entry(format!("{:?}", r.family)).or_default();
            if r.model.contains("wood") {
                f.0 += 1;
            } else {
                f.1 += 1;
            }
            if scaled {
                *scales.entry(format!("{:.2}", r.scale)).or_default() += 1;
            }
        }
        for (m, (n, sc)) in &by_model {
            println!("BRIDGE model {m}: {n} objects, {sc} scaled");
        }
        for (s, n) in &scales {
            println!("BRIDGE scale {s}: {n}");
        }
        for (f, (w, p)) in &by_family {
            println!("BRIDGE family {f}: wooden {w}, paved {p}");
        }
        let width_warnings = net
            .warnings
            .iter()
            .filter(|w| w.starts_with("bridge on"))
            .count();
        println!("BRIDGE width warnings {width_warnings}");
    }
    for rule in Rule::ALL {
        let n = violations.iter().filter(|v| v.rule == rule).count();
        println!("RULE {:24} {n}", rule.id());
    }
    // RULES_OUT=file: every finding as tab-separated rule, x, y, message, for comparing two runs
    if let Ok(path) = std::env::var("RULES_OUT") {
        let mut text = String::new();
        for v in &violations {
            // writing to a String cannot fail, so the Result carries no error
            let _ = writeln!(
                text,
                "{}\t{:.1}\t{:.1}\t{}",
                v.rule.id(),
                v.at.0,
                v.at.1,
                v.message
            );
        }
        std::fs::write(&path, text).expect("write RULES_OUT");
    }
    // JOINTS_OUT=file: every joint of every strip as tab-separated x, y, height, for comparing two runs
    if let Ok(path) = std::env::var("JOINTS_OUT") {
        let mut text = String::new();
        for strip in &profiles.strips {
            for j in &strip.joints {
                // writing to a String cannot fail, so the Result carries no error
                let _ = writeln!(text, "{:.2}\t{:.2}\t{:.3}", j.0, j.1, j.2);
            }
        }
        std::fs::write(&path, text).expect("write JOINTS_OUT");
    }
    // the joints the solve added inside pieces (a strip repeats a road for each), and the steepest grade and the
    // largest break of the grade within 25 m (along the strip) of a deck end or of a joint that lies within a
    // junction's patch and 4 m: the same measure for any version of the solve, to compare two
    {
        let (mut added, mut grade, mut change) =
            (0_usize, (0.0_f64, (0.0, 0.0)), (0.0_f64, (0.0, 0.0)));
        let mut in_zone = 0_usize;
        for strip in &profiles.strips {
            let mut own = strip.slots.clone();
            own.dedup();
            added += strip.slots.len() - own.len();
            let mut along = vec![0.0_f64];
            for w in strip.joints.windows(2) {
                let last = along.last().copied().unwrap_or(0.0);
                along.push(last + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
            }
            let mut anchors: Vec<f64> = Vec::new();
            for (k, a) in along.iter().enumerate() {
                let deck = |i: Option<usize>| {
                    i.and_then(|i| strip.bridge.get(i).copied())
                        .unwrap_or(false)
                };
                let joint = strip.joints[k];
                let at_deck_end = deck(k.checked_sub(1)) != deck(Some(k));
                let at_junction = junctions
                    .points
                    .iter()
                    .any(|j| (j.at.0 - joint.0).hypot(j.at.1 - joint.1) <= j.patch_m + 4.0);
                if at_deck_end || at_junction {
                    anchors.push(*a);
                }
            }
            let near = |a: f64| anchors.iter().any(|x| (x - a).abs() <= 25.0);
            let grade_of = |k: usize| {
                let run = along[k + 1] - along[k];
                (run >= 1.0).then(|| (strip.joints[k + 1].2 - strip.joints[k].2) / run)
            };
            for k in 0..strip.joints.len().saturating_sub(1) {
                if let Some(g) = grade_of(k)
                    && near(f64::midpoint(along[k], along[k + 1]))
                {
                    in_zone += 1;
                    if g.abs() > grade.0 {
                        grade = (g.abs(), (strip.joints[k].0, strip.joints[k].1));
                    }
                    if k > 0
                        && let Some(before) = grade_of(k - 1)
                        && near(along[k])
                    {
                        let jump = (g - before).abs();
                        if jump > 0.10 {
                            println!(
                                "RAMPBREAK ({:.0}, {:.0}) {jump:.3}",
                                strip.joints[k].0, strip.joints[k].1
                            );
                        }
                        if jump > change.0 {
                            change = (jump, (strip.joints[k].0, strip.joints[k].1));
                        }
                    }
                }
            }
        }
        println!(
            "RAMPZONE added joints {added}; segments in a ramp zone {in_zone}; steepest grade {:.3} at ({:.0}, {:.0}); largest break of the grade {:.3} at ({:.0}, {:.0})",
            grade.0, grade.1.0, grade.1.1, change.0, change.1.0, change.1.1
        );
    }
    for v in violations
        .iter()
        .filter(|v| v.rule == Rule::BridgeBlocksRoad)
    {
        println!("BLOCKS at ({:.0}, {:.0}): {}", v.at.0, v.at.1, v.message);
    }
    for v in violations
        .iter()
        .filter(|v| matches!(v.rule, Rule::BridgeBuried | Rule::BridgePostFloats))
    {
        println!(
            "{} at ({:.0}, {:.0}): {}",
            v.rule.id().to_uppercase(),
            v.at.0,
            v.at.1,
            v.message
        );
    }
    // the spans with ground above the underside of their deck (no air kept), on the original ground and after
    // the shaping
    {
        let before = spans_above_underside(&base, &spans);
        let after = spans_above_underside(&conformed.heightmap, &spans);
        let stretches: std::collections::BTreeSet<&str> =
            spans.iter().map(|s| s.stretch.as_str()).collect();
        println!(
            "ABOVE bridges with decks {}, spans parts {}: bridges with ground above the underside before {} after {}",
            stretches.len(),
            spans.len(),
            before.len(),
            after.len()
        );
        println!(
            "ABOVE bridge_buried findings {} (the same measure as the count after: {})",
            violations
                .iter()
                .filter(|v| v.rule == Rule::BridgeBuried)
                .count(),
            after.len()
        );
        // the deepest cut below the original ground within the width of each deck
        let mut cuts: BTreeMap<String, (f64, (f64, f64))> = BTreeMap::new();
        let cell = f64::from(base.cell_m);
        for span in &spans {
            let (lo, hi) = (
                (
                    span.first.0.min(span.second.0) - 12.0,
                    span.first.1.min(span.second.1) - 12.0,
                ),
                (
                    span.first.0.max(span.second.0) + 12.0,
                    span.first.1.max(span.second.1) + 12.0,
                ),
            );
            let first = |v: f64| (v / cell).floor().max(0.0) as u32;
            for row in first(lo.1)..=first(hi.1) {
                for col in first(lo.0)..=first(hi.0) {
                    let p = (f64::from(col) * cell, f64::from(row) * cell);
                    let Some((a, c)) = span.locate(p) else {
                        continue;
                    };
                    if a < 0.0 || a > span.length() || c.abs() > span.half_width_at(a) + 6.0 {
                        continue;
                    }
                    let cut =
                        f64::from(base.at(col, row)) - f64::from(conformed.heightmap.at(col, row));
                    let e = cuts.entry(span.stretch.clone()).or_insert((0.0, p));
                    if cut > e.0 {
                        *e = (cut, p);
                    }
                }
            }
        }
        // ground lower than the deck's ceiling (deck less what hangs and the air) where the original ground was not:
        // an over-cut (a road below cuts there legitimately)
        let mut over: BTreeMap<String, (f64, (f64, f64))> = BTreeMap::new();
        for span in &spans {
            let first = |v: f64| (v / cell).floor().max(0.0) as u32;
            let (lo, hi) = (
                (
                    span.first.0.min(span.second.0) - 12.0,
                    span.first.1.min(span.second.1) - 12.0,
                ),
                (
                    span.first.0.max(span.second.0) + 12.0,
                    span.first.1.max(span.second.1) + 12.0,
                ),
            );
            for row in first(lo.1)..=first(hi.1) {
                for col in first(lo.0)..=first(hi.0) {
                    let p = (f64::from(col) * cell, f64::from(row) * cell);
                    let Some((a, c)) = span.locate(p) else {
                        continue;
                    };
                    if a < 0.0 || a > span.length() || c.abs() > span.half_width_at(a) {
                        continue;
                    }
                    let ceiling = span.deck_at(a) - span.hang_at(a) - 1.0;
                    let (orig, shaped) = (
                        f64::from(base.at(col, row)),
                        f64::from(conformed.heightmap.at(col, row)),
                    );
                    let deficit = ceiling.min(orig) - shaped;
                    if deficit > 0.1 {
                        let e = over.entry(span.stretch.clone()).or_insert((0.0, p));
                        if deficit > e.0 {
                            *e = (deficit, p);
                        }
                    }
                }
            }
        }
        let mut deepest: Vec<_> = over.iter().collect();
        deepest.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        println!(
            "OVERCUT bridges with ground under the deck lower than min(original, ceiling) by 0.1 m: {}",
            over.len()
        );
        for (stretch, (d, at)) in deepest.iter().take(10) {
            println!("OVERCUT {stretch} at ({:.0}, {:.0}): {d:.2} m", at.0, at.1);
        }
        let mut worst: Vec<_> = cuts.iter().collect();
        worst.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        println!(
            "CUT deepest cut below the original ground near a deck: overall max {:.2} m",
            worst.first().map_or(0.0, |w| w.1.0)
        );
        for (stretch, (cut, at)) in worst.iter().take(10) {
            println!("CUT {stretch} at ({:.0}, {:.0}): {cut:.2} m", at.0, at.1);
        }
        for a in &after {
            println!(
                "ABOVE after {} at ({:.0}, {:.0}): {:.2} m, {} vertices",
                a.stretch, a.at.0, a.at.1, a.above_m, a.vertices
            );
        }
    }
    // every bridge over a road: what it is built from, whether it was slid, what the road needs and the
    // clearance measured at the crossing
    for fit in net.bridge_fits.iter().filter(|f| !f.below.is_empty()) {
        for b in &fit.below {
            let reached = profiles
                .clearances
                .iter()
                .find(|c| (c.at.0 - b.at.0).hypot(c.at.1 - b.at.1) < 0.5)
                .map_or_else(
                    || "not measured".to_string(),
                    |c| format!("{:.2} m", c.reached),
                );
            println!(
                "BELOW {} over {} at ({:.0}, {:.0}) station {:.1} m: {} slid {:.2} m grown {:.2}/{:.2} m part_start {:.2} m needs {:.1}..{:.1} missing {:.2} m placed {} clearance {reached}",
                fit.stretch,
                b.lower,
                b.at.0,
                b.at.1,
                b.station,
                fit.kind,
                fit.slid,
                fit.grown.0,
                fit.grown.1,
                fit.part_start,
                b.interval.0,
                b.interval.1,
                b.missing,
                b.placed
            );
        }
    }
    // the spec's "How it is judged" 2 and 3 in one place, and the table of every bridge: OSM length, what it is built
    // from, growth at each end and the turn of the road it grew into, ground above the deck's underside (on the original
    // ground and after the shaping), solid parts on a road below
    {
        let before = spans_above_underside(&base, &spans);
        let after = spans_above_underside(&conformed.heightmap, &spans);
        let count = |rule: Rule| violations.iter().filter(|v| v.rule == rule).count();
        let fits = &net.bridge_fits;
        let kind_of = |k: &naves_core::bridgekind::BridgeKind| match k {
            naves_core::bridgekind::BridgeKind::Fill => "fill".to_string(),
            naves_core::bridgekind::BridgeKind::Embankment => "embankment".to_string(),
            naves_core::bridgekind::BridgeKind::Culvert { .. } => "culvert".to_string(),
            naves_core::bridgekind::BridgeKind::Panels { .. } => "panels".to_string(),
            naves_core::bridgekind::BridgeKind::Model { model, .. }
            | naves_core::bridgekind::BridgeKind::Curve { model, .. } => model
                .rsplit('\\')
                .next()
                .unwrap_or(model)
                .trim_end_matches(".p3d")
                .to_string(),
        };
        let built = fits
            .iter()
            .filter(|f| !matches!(f.kind, naves_core::bridgekind::BridgeKind::Fill))
            .count();
        // a deck grown at an end (positive growth) around the turn of the road there
        let grown_turns: Vec<f64> = fits
            .iter()
            .flat_map(|f| {
                [(f.grown.0, f.turn_deg.0), (f.grown.1, f.turn_deg.1)]
                    .into_iter()
                    .filter(|(g, _)| *g > 1e-9)
                    .map(|(_, t)| t)
            })
            .collect();
        let max_turn = grown_turns.iter().copied().fold(0.0_f64, f64::max);
        let over_turn = grown_turns.iter().filter(|t| **t > 5.0).count();
        let blocks = count(Rule::BridgeBlocksRoad);
        let buried = count(Rule::BridgeBuried);
        println!(
            "JUDGED bridges {} built as a part {built} plain road (fill) {}",
            fits.len(),
            fits.len() - built
        );
        println!(
            "JUDGED grown deck ends {} the largest turn {max_turn:.1} deg, over 5 deg: {over_turn}",
            grown_turns.len()
        );
        println!(
            "JUDGED bridges with ground above the underside: before the shaping {} after {} (bridge_buried findings {buried})",
            before.len(),
            after.len()
        );
        println!(
            "JUDGED solid parts on a road below: bridge_blocks_road findings {blocks}; bridge_clearance {}",
            count(Rule::BridgeClearance)
        );
        for f in fits {
            let above = |list: &[naves_core::conform::AboveUnderside]| {
                list.iter()
                    .find(|a| a.stretch == f.stretch)
                    .map_or("-".to_string(), |a| {
                        format!("{:.2} m/{}", a.above_m, a.vertices)
                    })
            };
            let solid: Vec<String> = f
                .below
                .iter()
                .filter(|b| b.placed && b.missing > 0.05)
                .map(|b| format!("{:.1} m", b.missing))
                .collect();
            println!(
                "BRIDGETABLE {}\t{:.1}\t{}\t{:+.2}/{:+.2}\t{:.1}/{:.1}\t{:.2}\t{}\t{}\t{}\t{}\t({:.0}, {:.0})",
                f.stretch,
                f.length,
                kind_of(&f.kind),
                f.grown.0,
                f.grown.1,
                f.turn_deg.0,
                f.turn_deg.1,
                f.slid,
                f.below.len(),
                above(&before),
                above(&after),
                if solid.is_empty() {
                    "-".to_string()
                } else {
                    solid.join(", ")
                },
                f.at.0,
                f.at.1
            );
        }
    }
    // roads far from the ground: by family, the extremes and the distribution of |off_ground_m|
    {
        println!("off ground: family, pieces, over the allowance, p50/p90/max |off_ground_m|");
        let mut by_family: BTreeMap<String, Vec<&PieceCheck>> = BTreeMap::new();
        for p in pieces.iter().filter(|p| !p.off_ground_m.is_nan()) {
            by_family
                .entry(format!("{:?}", p.family))
                .or_default()
                .push(p);
        }
        for (family, list) in &by_family {
            let over = list
                .iter()
                .filter(|p| {
                    p.off_ground_m.abs() > naves_core::limits::earthwork_allowance_m(p.side_slope)
                })
                .count();
            let mut abs: Vec<f64> = list.iter().map(|p| p.off_ground_m.abs()).collect();
            println!(
                "  OFFGROUND {family:5} {:6} {over:4}   {:.1}/{:.1}/{:.1}",
                list.len(),
                pct(&mut abs, 0.5),
                pct(&mut abs, 0.9),
                pct(&mut abs, 1.0)
            );
        }
        let by_height =
            |a: &&PieceCheck, b: &&PieceCheck| a.off_ground_m.total_cmp(&b.off_ground_m);
        let all: Vec<&PieceCheck> = pieces.iter().filter(|p| !p.off_ground_m.is_nan()).collect();
        if let (Some(cut), Some(bank)) = (
            all.iter().copied().min_by(by_height),
            all.iter().copied().max_by(by_height),
        ) {
            for (what, p) in [("deepest cut", cut), ("highest embankment", bank)] {
                println!(
                    "  OFFGROUND {what}: {:.1} m, side slope {:.2}, allowance {:.0} m, at ({:.0},{:.0}), {:?}",
                    p.off_ground_m,
                    p.side_slope,
                    naves_core::limits::earthwork_allowance_m(p.side_slope),
                    f64::midpoint(p.start.0, p.end.0),
                    f64::midpoint(p.start.1, p.end.1),
                    p.family
                );
            }
        }
        for v in violations
            .iter()
            .filter(|v| v.rule == Rule::RoadFarFromGround)
        {
            println!(
                "  OFFGROUND violation at ({:.0},{:.0}): {}",
                v.at.0, v.at.1, v.message
            );
        }
    }
    println!("sizes (m, % or degrees as named); '>t' counts values above t");
    dist_line(
        "road_misses_terrain miss m",
        pieces
            .iter()
            .filter(|p| p.miss_m > MAX_MISS_M)
            .map(|p| p.miss_m)
            .collect(),
        &[0.5, 1.0, 2.0, 5.0],
    );
    dist_line(
        "road_conflict m",
        conformed
            .conflicts
            .iter()
            .map(|c| c.height_difference_m)
            .collect(),
        &[1.0, 2.0, 5.0, 10.0],
    );
    dist_line(
        "road_gap m",
        net.gaps.iter().map(|g| g.gap_m).collect(),
        &[1.0, 2.0, 5.0, 10.0],
    );
    dist_line(
        "road_grade (grade) %",
        profiles
            .excesses
            .iter()
            .filter(|e| e.kind == naves_core::profile::GradeExcessKind::Grade)
            .map(|e| e.grade.abs() * 100.0)
            .collect(),
        &[35.0, 50.0, 100.0, 200.0],
    );
    dist_line(
        "road_grade (vertical radius) m",
        profiles
            .excesses
            .iter()
            .filter(|e| e.kind == naves_core::profile::GradeExcessKind::VerticalBend)
            .map(|e| 1.0 / e.grade.abs().max(1e-9))
            .collect(),
        &[],
    );
    // the not-drivable runs: numbers are in the message
    let num_after = |text: &str, key: &str| -> Option<f64> {
        let rest = text.split(key).nth(1)?;
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    let nd: Vec<&naves_core::validate::Violation> = violations
        .iter()
        .filter(|v| v.rule == Rule::RoadNotDrivable)
        .collect();
    dist_line(
        "road_not_drivable grade %",
        nd.iter()
            .filter_map(|v| num_after(&v.message, "Not drivable: "))
            .collect(),
        &[50.0, 100.0, 200.0],
    );
    dist_line(
        "road_not_drivable length m",
        nd.iter()
            .filter_map(|v| num_after(&v.message, " % over "))
            .collect(),
        &[25.0, 100.0],
    );
    dist_line(
        "road_not_drivable cross fall %",
        nd.iter()
            .filter_map(|v| num_after(&v.message, "(and "))
            .collect(),
        &[30.0, 50.0, 100.0],
    );
    dist_line(
        "path_too_steep deg",
        steep_paths.iter().map(|s| s.slope_deg).collect(),
        &[55.0, 60.0, 70.0],
    );
    let open: BTreeSet<&str> = net.gaps.iter().map(|g| g.stretch.as_str()).collect();
    println!(
        "STATS pieces {} checked_pieces {} stretches {} open {} closed {} not_drivable_m {:.0} max_cut_m {:.1} max_fill_m {:.1} largest_miss_m {:.2} max_grade {:.2} capped_vertices {}",
        net.roads.len(),
        pieces.len(),
        graph.stretches.len(),
        open.len(),
        graph.stretches.len().saturating_sub(open.len()),
        pieces
            .iter()
            .filter(|p| p.state == DriveState::NotDrivable)
            .map(len)
            .sum::<f64>(),
        conformed.max_cut_m,
        conformed.max_fill_m,
        pieces.iter().map(|p| p.miss_m).fold(0.0, f64::max),
        pieces.iter().map(|p| p.grade).fold(0.0, f64::max),
        conformed.capped.len()
    );

    // ---- causes of misses
    println!("\n#### SECTION: causes of misses (one cause per piece, tested in the order printed)");
    let edge_m = 3.0 * cell;
    let dh_limit = 0.3;
    let kink_limit = 1.0;
    let map_m = project.map_size_m();
    let cap_reach = MAX_EARTHWORK_M + 2.0 * cell;
    println!(
        "(the two margins for 'other road' are printed per variant below) thresholds: bridge = chain neighbour is a bridge piece, or the piece's chord within one piece length of a bridge piece's end; map edge = an end within {edge_m:.1} m (3 cells) of the border; other road = edge-to-edge clearance below the variant's margin (3 cells, or a fixed 10 m) at one of 5 samples, planned height difference > {dh_limit} m (different) else same; hairpin = same rule for another part of the same strip, more than 1.4 d + 3 m of road away; capped = a capped vertex within {cap_reach:.1} m (60 m + 2 cells) of the chord; kink = change of planned grade at one of the piece's own joints > {kink_limit} %/m; bend = heading change over the piece > 0.001 rad"
    );
    let bridge_ends: Vec<(f64, f64)> = net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Bridge)
        .flat_map(|r| [(r.start.x, r.start.y), (r.end.x, r.end.y)])
        .collect();
    let mut bridge_next: BTreeSet<usize> = BTreeSet::new();
    for chain in &net.chains {
        for (i, &slot) in chain.iter().enumerate() {
            let is_bridge = |j: Option<usize>| {
                j.and_then(|j| chain.get(j))
                    .is_some_and(|&s| net.roads[s].kind == PlacedKind::Bridge)
            };
            if is_bridge(i.checked_sub(1)) || is_bridge(Some(i + 1)) {
                bridge_next.insert(slot);
            }
        }
    }
    let mut cap_grid: BTreeMap<(i64, i64), Vec<(f64, f64)>> = BTreeMap::new();
    for c in &conformed.capped {
        cap_grid
            .entry((bucket(c.0), bucket(c.1)))
            .or_default()
            .push(*c);
    }
    let mut recs_main: Vec<Rec> = Vec::new();
    let mut recs_strict: Vec<Rec> = Vec::new();
    for (variant, near) in [("3 cells", 3.0 * cell), ("fixed 10 m", 10.0)] {
        println!("--- variant: other-road/hairpin margin {variant} = {near:.1} m edge to edge");
        let mut recs: Vec<Rec> = Vec::new();
        let mut no_segment = 0usize;
        // pieces missing by more than 0.5 m whose cause is another road at a different height: all, with a ring
        // vertex given to another core that is also within one cell of the other road's width (contested), with
        // such a vertex that is not (taken without need), with only the latter
        let mut ring = [0usize; 5];
        for p in pieces.iter().filter(|p| p.miss_m > MAX_MISS_M) {
            let Some(&own) = slot_seg.get(&p.slot) else {
                no_segment += 1;
                continue;
            };
            let s = &segs[own];
            let length = len(p).max(0.5);
            let mid = ((s.a.0 + s.b.0) / 2.0, (s.a.1 + s.b.1) / 2.0);
            let (mut other_diff, mut other_same, mut self_diff) = (false, false, false);
            for gx in bucket(mid.0) - 1..=bucket(mid.0) + 1 {
                for gy in bucket(mid.1) - 1..=bucket(mid.1) + 1 {
                    for &j in grid.get(&(gx, gy)).map_or(&[][..], Vec::as_slice) {
                        let o = &segs[j];
                        if j == own || o.bridge {
                            continue;
                        }
                        for k in 0..=4 {
                            let t = f64::from(k) / 4.0;
                            let q = (s.a.0 + t * (s.b.0 - s.a.0), s.a.1 + t * (s.b.1 - s.a.1));
                            let qh = s.a.2 + t * (s.b.2 - s.a.2);
                            let (d, u) = seg_dist(q, (o.a.0, o.a.1), (o.b.0, o.b.1));
                            let oh = o.a.2 + u * (o.b.2 - o.a.2);
                            let clear = d - strips[s.strip].half_width - strips[o.strip].half_width;
                            if clear >= near {
                                continue;
                            }
                            let different = (qh - oh).abs() > dh_limit;
                            if o.strip == s.strip {
                                let run = (o.along + u * (o.b.0 - o.a.0).hypot(o.b.1 - o.a.1)
                                    - (s.along + t * length))
                                    .abs();
                                if run <= 1.4 * d + 3.0 || o.index.abs_diff(s.index) <= 1 {
                                    continue;
                                }
                                self_diff |= different;
                            } else if different {
                                other_diff = true;
                            } else {
                                other_same = true;
                            }
                        }
                    }
                }
            }
            // nearest capped vertex
            let mut cap_d = f64::INFINITY;
            for gx in bucket(mid.0) - 2..=bucket(mid.0) + 2 {
                for gy in bucket(mid.1) - 2..=bucket(mid.1) + 2 {
                    for c in cap_grid.get(&(gx, gy)).map_or(&[][..], Vec::as_slice) {
                        cap_d = cap_d.min(seg_dist(*c, p.start, p.end).0);
                    }
                }
            }
            // change of planned grade at the piece's own joints, %/m
            let grade_of =
                |g: &Seg| (g.b.2 - g.a.2) / (g.b.0 - g.a.0).hypot(g.b.1 - g.a.1).max(0.5);
            let seg_len = |g: &Seg| (g.b.0 - g.a.0).hypot(g.b.1 - g.a.1).max(0.5);
            let mut kink = 0.0_f64;
            if s.index > 0 && own > 0 && segs[own - 1].strip == s.strip {
                let o = &segs[own - 1];
                kink = kink.max(
                    (grade_of(s) - grade_of(o)).abs() / ((seg_len(s) + seg_len(o)) / 2.0) * 100.0,
                );
            }
            if own + 1 < segs.len() && segs[own + 1].strip == s.strip {
                let o = &segs[own + 1];
                kink = kink.max(
                    (grade_of(s) - grade_of(o)).abs() / ((seg_len(s) + seg_len(o)) / 2.0) * 100.0,
                );
            }
            let road = &net.roads[p.slot];
            let turn = (road.end.heading - road.start.heading + std::f64::consts::PI)
                .rem_euclid(std::f64::consts::TAU)
                - std::f64::consts::PI;
            let at_edge = |q: (f64, f64)| {
                q.0 < edge_m || q.1 < edge_m || q.0 > map_m - edge_m || q.1 > map_m - edge_m
            };
            let cause = if bridge_next.contains(&p.slot)
                || bridge_ends
                    .iter()
                    .any(|e| seg_dist(*e, p.start, p.end).0 <= length)
            {
                "1 bridge end"
            } else if at_edge(p.start) || at_edge(p.end) {
                "2 map edge"
            } else if other_diff {
                "3 other road, different height"
            } else if self_diff {
                "4 same road (hairpin leg), different height"
            } else if other_same {
                "5 other road, same height (overlap/junction)"
            } else if cap_d <= cap_reach {
                "6 earthworks capped near"
            } else if kink > kink_limit {
                "7 grade change at own joint"
            } else if turn.abs() > 0.001 {
                "8 bend (arc)"
            } else {
                "9 unknown"
            };
            if cause.starts_with("3 ") && p.miss_m > 0.5 {
                let hw = strips[s.strip].half_width;
                let reach = hw + cell;
                let (mut contested, mut needless, mut by_patch) = (false, false, false);
                let c0 = ((s.a.0.min(s.b.0) - reach) / cell).floor().max(0.0) as u32;
                let c1 = ((s.a.0.max(s.b.0) + reach) / cell).ceil().max(0.0) as u32;
                let r0 = ((s.a.1.min(s.b.1) - reach) / cell).floor().max(0.0) as u32;
                let r1 = ((s.a.1.max(s.b.1) + reach) / cell).ceil().max(0.0) as u32;
                for row in r0..=r1.min(hm.size - 1) {
                    for col in c0..=c1.min(hm.size - 1) {
                        let v = (f64::from(col) * cell, f64::from(row) * cell);
                        let (d, t) = seg_dist(v, (s.a.0, s.a.1), (s.b.0, s.b.1));
                        if d > reach {
                            continue;
                        }
                        let own_h = s.a.2 + t * (s.b.2 - s.a.2);
                        if (f64::from(hm.at(col, row)) - own_h).abs() <= dh_limit {
                            continue;
                        }
                        // not taken: the strip itself has this height there (a neighbouring piece of the same
                        // strip, a bend)
                        let mut own_strip = false;
                        let mut near_other = false;
                        for gx in bucket(v.0) - 1..=bucket(v.0) + 1 {
                            for gy in bucket(v.1) - 1..=bucket(v.1) + 1 {
                                for &j in grid.get(&(gx, gy)).map_or(&[][..], Vec::as_slice) {
                                    let o = &segs[j];
                                    if o.bridge {
                                        continue;
                                    }
                                    let (od, u) = seg_dist(v, (o.a.0, o.a.1), (o.b.0, o.b.1));
                                    let oh = o.a.2 + u * (o.b.2 - o.a.2);
                                    if o.strip == s.strip {
                                        own_strip |= od <= hw + 1.5 * cell
                                            && (f64::from(hm.at(col, row)) - oh).abs() <= dh_limit;
                                    } else if od <= strips[o.strip].half_width + cell
                                        && (oh - own_h).abs() > dh_limit
                                    {
                                        near_other = true;
                                    }
                                }
                            }
                        }
                        if own_strip {
                            continue;
                        }
                        if near_other {
                            contested = true;
                        } else {
                            needless = true;
                            if patches
                                .iter()
                                .any(|q| (q.at.0 - v.0).hypot(q.at.1 - v.1) <= q.radius)
                            {
                                by_patch = true;
                            }
                        }
                    }
                }
                ring[0] += 1;
                ring[1] += usize::from(contested);
                ring[2] += usize::from(needless);
                ring[3] += usize::from(needless && !contested);
                ring[4] += usize::from(needless && by_patch);
            }
            recs.push(Rec {
                slot: p.slot,
                cause,
                len: length,
                miss: p.miss_m,
                kink,
                cap_d,
            });
        }
        println!(
            "RINGTAKEN {variant}: pieces missing > 0.5 m by another road at a different height {} | with a vertex within one cell of their width given to another core that is also within one cell of the other road's width {} | with such a vertex that is not (taken without need) {} | with only such vertices {} | of the needless, inside a level patch {}",
            ring[0], ring[1], ring[2], ring[3], ring[4]
        );
        println!("pieces with a miss but no profile segment (skipped): {no_segment}");
        for (title, lo, hi) in [
            ("MISS > 0.5 m", 0.5, f64::MAX),
            ("MISS 0.15 to 0.5 m", MAX_MISS_M, 0.5),
        ] {
            println!(
                "{title} [{variant}]: cause | pieces | km | miss p50 | miss p90 | kink p50 %/m | share with capped vertex within 3 cells"
            );
            let mut causes_here: BTreeMap<&str, Vec<&Rec>> = BTreeMap::new();
            for r in recs.iter().filter(|r| r.miss > lo && r.miss <= hi) {
                causes_here.entry(r.cause).or_default().push(r);
            }
            let mut total = 0usize;
            for (cause, list) in &causes_here {
                total += list.len();
                let mut m: Vec<f64> = list.iter().map(|r| r.miss).collect();
                let mut k: Vec<f64> = list.iter().map(|r| r.kink).collect();
                println!(
                    "CAUSE {variant:10} {title:20} | {cause:46} | {:5} | {:7.3} | {:6.2} | {:6.2} | {:6.2} | {:.2}",
                    list.len(),
                    list.iter().map(|r| r.len).sum::<f64>() / 1000.0,
                    pct(&mut m, 0.5),
                    pct(&mut m, 0.9),
                    pct(&mut k, 0.5),
                    list.iter().filter(|r| r.cap_d <= near + 3.0).count() as f64
                        / list.len() as f64
                );
            }
            println!("  total {total}");
        }
        if variant == "3 cells" {
            recs_main = recs;
        } else {
            recs_strict = recs;
        }
    }
    let by_slot: BTreeMap<usize, &PieceCheck> = pieces.iter().map(|p| (p.slot, p)).collect();
    let detail = |slot: usize| {
        let p = by_slot[&slot];
        let own_seg = slot_seg[&slot];
        let s = &segs[own_seg];
        let road = &net.roads[slot];
        let length = len(p).max(0.5);
        let dir = (
            (p.end.0 - p.start.0) / length,
            (p.end.1 - p.start.1) / length,
        );
        let right = (dir.1, -dir.0);
        let hw = p.width / 2.0;
        println!(
            "DETAIL slot {slot} stretch {} index {} {:?} {:?} model {} width {:.1} len {:.2} miss {:.2}",
            road.slot.stretch,
            road.slot.index,
            road.family,
            road.kind,
            road.model.rsplit('\\').next().unwrap_or(""),
            p.width,
            length,
            p.miss_m
        );
        let neighbour = |i: Option<usize>| {
            i.and_then(|i| segs.get(i))
                .filter(|o| o.strip == s.strip)
                .map_or_else(
                    || "-".to_string(),
                    |o| {
                        format!(
                            "{:.1}%",
                            (o.b.2 - o.a.2) / (o.b.0 - o.a.0).hypot(o.b.1 - o.a.1).max(0.5) * 100.0
                        )
                    },
                )
        };
        let own = slot_seg[&slot];
        println!(
            "  planned height {:.2} -> {:.2}, planned grade {:.1}%, previous segment {}, next segment {}; terrain at ends {:.2} -> {:.2}; base at ends {:.2} -> {:.2}",
            s.a.2,
            s.b.2,
            (s.b.2 - s.a.2) / length * 100.0,
            neighbour(own.checked_sub(1)),
            neighbour(Some(own + 1)),
            hm.sample(s.a.0, s.a.1).height,
            hm.sample(s.b.0, s.b.1).height,
            base.sample(s.a.0, s.a.1).height,
            base.sample(s.b.0, s.b.1).height
        );
        let corner = |u: f64, v: f64| {
            let q = (
                p.start.0 + dir.0 * u + right.0 * v,
                p.start.1 + dir.1 * u + right.1 * v,
            );
            f64::from(hm.sample(q.0, q.1).height)
        };
        let corners = (
            corner(0.0, -hw),
            corner(0.0, hw),
            corner(length, -hw),
            corner(length, hw),
        );
        println!(
            "  quad corners (terrain): near-left {:.2} near-right {:.2} far-left {:.2} far-right {:.2}",
            corners.0, corners.1, corners.2, corners.3
        );
        println!(
            "  grid vertices within one cell of the footprint: along across | terrain | quad plane | terrain-plane | planned at along | base"
        );
        let (c0, c1) = (
            ((p.start.0.min(p.end.0) - hw - cell) / cell)
                .floor()
                .max(0.0) as u32,
            ((p.start.0.max(p.end.0) + hw + cell) / cell).ceil() as u32,
        );
        let (r0, r1) = (
            ((p.start.1.min(p.end.1) - hw - cell) / cell)
                .floor()
                .max(0.0) as u32,
            ((p.start.1.max(p.end.1) + hw + cell) / cell).ceil() as u32,
        );
        for r in r0..=r1 {
            for c in c0..=c1 {
                let (x, y) = (f64::from(c) * cell, f64::from(r) * cell);
                let (u, v) = (
                    (x - p.start.0) * dir.0 + (y - p.start.1) * dir.1,
                    (x - p.start.0) * right.0 + (y - p.start.1) * right.1,
                );
                if u < -cell || u > length + cell || v.abs() > hw + cell {
                    continue;
                }
                let (tu, tv) = (
                    (u / length).clamp(0.0, 1.0),
                    ((v + hw) / (2.0 * hw)).clamp(0.0, 1.0),
                );
                let plane = corners.0 * (1.0 - tu) * (1.0 - tv)
                    + corners.1 * (1.0 - tu) * tv
                    + corners.2 * tu * (1.0 - tv)
                    + corners.3 * tu * tv;
                let terrain = f64::from(hm.at(c, r));
                let planned = s.a.2 + (u / length).clamp(0.0, 1.0) * (s.b.2 - s.a.2);
                let inside = u >= 0.0 && u <= length && v.abs() <= hw;
                println!(
                    "    {} {u:6.2} {v:6.2} | {terrain:8.2} | {plane:8.2} | {:6.2} | {planned:8.2} | {:8.2}",
                    if inside { "in " } else { "out" },
                    terrain - plane,
                    base.at(c, r)
                );
                if (terrain - planned).abs() > 0.5 {
                    // who holds this vertex: the closest part of each of the nearest roads
                    let mut near_segs: Vec<(f64, f64, usize)> = segs
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != own_seg)
                        .map(|(i, g)| {
                            let (d, t) = seg_dist((x, y), (g.a.0, g.a.1), (g.b.0, g.b.1));
                            (d, t, i)
                        })
                        .filter(|(d, _, _)| *d < 40.0)
                        .collect();
                    near_segs.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let mut seen_strips: Vec<usize> = Vec::new();
                    println!(
                        "        vertex is {:.2} m from planned; nearest road parts (core reach = half width + 1.5 cells):",
                        terrain - planned
                    );
                    for (d, t, i) in near_segs {
                        let g = &segs[i];
                        if seen_strips.contains(&g.strip) {
                            continue;
                        }
                        seen_strips.push(g.strip);
                        if seen_strips.len() > 4 {
                            break;
                        }
                        println!(
                            "          strip {} (own strip: {}, rank {}, bridge {}): {d:.1} m away, core reaches {:.1} m, planned height there {:.2}",
                            g.strip,
                            g.strip == s.strip,
                            strips[g.strip].rank,
                            g.bridge,
                            strips[g.strip].half_width + 1.5 * cell,
                            g.a.2 + t * (g.b.2 - g.a.2)
                        );
                    }
                }
            }
        }
    };
    for (variant, recs) in [("3 cells", &recs_main), ("fixed 10 m", &recs_strict)] {
        let mut unknown: Vec<&Rec> = recs
            .iter()
            .filter(|r| r.cause == "9 unknown" && r.miss > 0.5)
            .collect();
        unknown.sort_by(|a, b| b.miss.total_cmp(&a.miss));
        println!(
            "UNKNOWN group [{variant} margin] (miss > 0.5 m): {} pieces; ten examples spread over the group by miss (largest first)",
            unknown.len()
        );
        let picks: Vec<&Rec> = if unknown.len() <= 10 {
            unknown.clone()
        } else {
            (0..10)
                .map(|i| unknown[i * (unknown.len() - 1) / 9])
                .collect()
        };
        for r in &picks {
            let p = by_slot[&r.slot];
            let road = &net.roads[r.slot];
            println!(
                "UNKNOWN_EX [{variant}] slot {} ({:.1},{:.1})-({:.1},{:.1}) {:?} {:?} {} len {:.1} miss {:.2} grade {:.1}% fall {:.1}% kink {:.2}%/m capped_d {:.0}",
                r.slot,
                p.start.0,
                p.start.1,
                p.end.0,
                p.end.1,
                road.family,
                road.kind,
                road.model.rsplit('\\').next().unwrap_or(""),
                r.len,
                r.miss,
                p.grade * 100.0,
                p.cross_fall * 100.0,
                r.kink,
                if r.cap_d.is_finite() { r.cap_d } else { -1.0 }
            );
        }
        let mut detail_slots: Vec<usize> = Vec::new();
        if !picks.is_empty() {
            for i in [0usize, picks.len() / 2, picks.len() * 3 / 4] {
                let slot = picks[i.min(picks.len() - 1)].slot;
                if !detail_slots.contains(&slot) {
                    detail_slots.push(slot);
                }
            }
        }
        for slot in &detail_slots {
            println!("DETAIL of an unknown piece [{variant} margin]");
            detail(*slot);
        }
    }

    // ---- cut against fill by side slope of the original ground
    println!("\n#### SECTION: cut and fill by the side slope of the original ground");
    println!(
        "side slope = |base(+10 m) - base(-10 m)| / 20 m across the piece, mean of 3 stations; surface = finished terrain at the road edges/centre; delta = finished minus original (negative: the road is cut into the ground); fill extent = distance from the downhill edge to where finished minus original first falls below 0.25 m, counted only where it is above 0.25 m at the edge (not met within 70 m counts as 70)"
    );
    let mut cfs: Vec<Cf> = Vec::new();
    let at_h = |m: &Heightmap, q: (f64, f64)| f64::from(m.sample(q.0, q.1).height);
    for p in pieces.iter().filter(|p| net.roads[p.slot].drivable) {
        let length = len(p);
        if length < 0.5 {
            continue;
        }
        let dir = (
            (p.end.0 - p.start.0) / length,
            (p.end.1 - p.start.1) / length,
        );
        let right = (dir.1, -dir.0);
        let hw = p.width / 2.0;
        let (mut slope, mut up, mut mid, mut down, mut extent) = (0.0, 0.0, 0.0, 0.0, None::<f64>);
        let mut inside = true;
        let stations = [0.15, 0.5, 0.85];
        for t in stations {
            let c = (
                p.start.0 + dir.0 * length * t,
                p.start.1 + dir.1 * length * t,
            );
            let off = |d: f64| (c.0 + right.0 * d, c.1 + right.1 * d);
            let (hr, hl) = (at_h(&base, off(10.0)), at_h(&base, off(-10.0)));
            let sign = if hr >= hl { 1.0 } else { -1.0 };
            slope += (hr - hl).abs() / 20.0 / 3.0;
            let delta = |q: (f64, f64)| at_h(hm, q) - at_h(&base, q);
            up += delta(off(sign * hw)) / 3.0;
            mid += delta(c) / 3.0;
            down += delta(off(-sign * hw)) / 3.0;
            if delta(off(-sign * hw)) > 0.25 {
                let mut found = 70.0;
                for k in 0..=70 {
                    let q = off(-sign * (hw + f64::from(k)));
                    if q.0 < 0.0 || q.1 < 0.0 || q.0 > map_m || q.1 > map_m {
                        inside = false;
                        break;
                    }
                    if delta(q) < 0.25 {
                        found = f64::from(k);
                        break;
                    }
                }
                extent = Some(extent.map_or(found, |e: f64| e.max(found)));
            }
        }
        if inside {
            cfs.push(Cf {
                slope,
                len: length,
                up,
                mid,
                down,
                extent,
            });
        }
    }
    let bands = [
        (0.0, 0.10),
        (0.10, 0.20),
        (0.20, 0.35),
        (0.35, 0.60),
        (0.60, 99.0),
    ];
    println!(
        "CF band | pieces | km | uphill edge p50 p90 | centre p50 p90 | downhill edge p50 p90 | share cut > 0.5 m at uphill edge | share fill > 0.5 m at downhill edge | pieces with fill at downhill edge | fill extent m p50 p90 | share of those not met within 60 m"
    );
    for (lo, hi) in bands {
        let list: Vec<&Cf> = cfs
            .iter()
            .filter(|c| c.slope >= lo && c.slope < hi)
            .collect();
        if list.is_empty() {
            continue;
        }
        let mut u: Vec<f64> = list.iter().map(|c| c.up).collect();
        let mut m: Vec<f64> = list.iter().map(|c| c.mid).collect();
        let mut d: Vec<f64> = list.iter().map(|c| c.down).collect();
        let mut ex: Vec<f64> = list.iter().filter_map(|c| c.extent).collect();
        let n = list.len() as f64;
        println!(
            "CF {:3.0}-{:<3.0}% | {:5} | {:6.1} | {:6.2} {:6.2} | {:6.2} {:6.2} | {:6.2} {:6.2} | {:.2} | {:.2} | {:5} | {:5.1} {:5.1} | {:.2}",
            lo * 100.0,
            hi.min(9.99) * 100.0,
            list.len(),
            list.iter().map(|c| c.len).sum::<f64>() / 1000.0,
            pct(&mut u, 0.5),
            pct(&mut u, 0.9),
            pct(&mut m, 0.5),
            pct(&mut m, 0.9),
            pct(&mut d, 0.5),
            pct(&mut d, 0.9),
            list.iter().filter(|c| c.up < -0.5).count() as f64 / n,
            list.iter().filter(|c| c.down > 0.5).count() as f64 / n,
            ex.len(),
            pct(&mut ex, 0.5),
            pct(&mut ex, 0.9),
            list.iter()
                .filter(|c| c.extent.is_some_and(|e| e >= 60.0))
                .count() as f64
                / ex.len().max(1) as f64
        );
        println!(
            "CFX {:3.0}-{:<3.0}% | share of pieces with fill at the downhill edge > 2 m {:.2}, > 5 m {:.2} | share with the whole width in cut (downhill edge not above the original by more than 0.25 m, uphill edge below it) {:.2} | share with the centre line above the original by more than 0.5 m {:.2}",
            lo * 100.0,
            hi.min(9.99) * 100.0,
            list.iter().filter(|c| c.down > 2.0).count() as f64 / n,
            list.iter().filter(|c| c.down > 5.0).count() as f64 / n,
            list.iter().filter(|c| c.down <= 0.25 && c.up < 0.0).count() as f64 / n,
            list.iter().filter(|c| c.mid > 0.5).count() as f64 / n
        );
    }

    // ---- the extremes, checked by hand
    println!("\n#### SECTION: places to look at");
    let inspect_radius: f64 = std::env::var("INSPECT_R")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30.0);
    let inspect = |label: &str, x: f64, y: f64| {
        println!(
            "\nINSPECT {label} at ({x:.1},{y:.1}): base {:.1} m, finished {:.1} m, base slope {:.0} deg",
            base.sample(x, y).height,
            hm.sample(x, y).height,
            base.sample(x, y).slope_deg()
        );
        for v in violations
            .iter()
            .filter(|v| (v.at.0 - x).hypot(v.at.1 - y) <= 50.0)
        {
            println!(
                "  violation {} ({:.1},{:.1}) {}",
                v.rule.id(),
                v.at.0,
                v.at.1,
                v.message
            );
        }
        let mut close: Vec<(f64, usize)> = segs
            .iter()
            .enumerate()
            .map(|(i, g)| (seg_dist((x, y), (g.a.0, g.a.1), (g.b.0, g.b.1)).0, i))
            .filter(|(d, _)| *d <= inspect_radius)
            .collect();
        close.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut dir_here = (1.0, 0.0);
        for (n, (d, i)) in close.iter().take(24).enumerate() {
            let g = &segs[*i];
            let l = (g.b.0 - g.a.0).hypot(g.b.1 - g.a.1).max(0.5);
            if n == 0 {
                dir_here = ((g.b.0 - g.a.0) / l, (g.b.1 - g.a.1) / l);
            }
            let slot = strips[g.strip].slots.get(g.index).copied();
            let road = slot.map(|s| &net.roads[s]);
            let chk = slot.and_then(|s| by_slot.get(&s));
            println!(
                "  seg {i} d {d:5.1} strip {} stretch {} idx {} {:?} {:?} drv {} {} a({:.0},{:.0}) h {:.2} b({:.0},{:.0}) h {:.2} planned {:.0}% | terrain {:.2}/{:.2} base {:.2}/{:.2} | check grade {} fall {} miss {} {}",
                g.strip,
                road.map_or("?", |r| r.slot.stretch.as_str()),
                road.map_or(0, |r| r.slot.index),
                road.map(|r| r.kind),
                road.map(|r| r.family),
                road.is_some_and(|r| r.drivable),
                road.map_or("", |r| r.model.rsplit('\\').next().unwrap_or("")),
                g.a.0,
                g.a.1,
                g.a.2,
                g.b.0,
                g.b.1,
                g.b.2,
                (g.b.2 - g.a.2) / l * 100.0,
                hm.sample(g.a.0, g.a.1).height,
                hm.sample(g.b.0, g.b.1).height,
                base.sample(g.a.0, g.a.1).height,
                base.sample(g.b.0, g.b.1).height,
                chk.map_or("-".to_string(), |c| format!("{:.0}%", c.grade * 100.0)),
                chk.map_or("-".to_string(), |c| format!("{:.0}%", c.cross_fall * 100.0)),
                chk.map_or("-".to_string(), |c| format!("{:.2}", c.miss_m)),
                chk.map_or(String::new(), |c| format!("{:?}", c.state))
            );
        }
        // the limits the earthworks put on a vertex here: the highest "lower" and the lowest "upper" over all
        // road parts within 200 m (straight-line approximation of the chamfer distance, from the core's edge)
        {
            let nat = f64::from(base.sample(x, y).slope_deg()).to_radians().tan();
            let (fill, cut) = ((1.5 * nat).clamp(0.667, 1.0), (1.5 * nat).clamp(1.0, 2.0));
            let mut lows: Vec<(f64, usize, f64)> = Vec::new();
            let mut ups: Vec<(f64, usize, f64)> = Vec::new();
            for (i, g) in segs.iter().enumerate() {
                if g.bridge {
                    continue;
                }
                let (d, t) = seg_dist((x, y), (g.a.0, g.a.1), (g.b.0, g.b.1));
                let reach = strips[g.strip].half_width + 1.5 * cell;
                let dc = (d - reach).max(0.0);
                if dc > 200.0 {
                    continue;
                }
                let h = g.a.2 + t * (g.b.2 - g.a.2);
                lows.push((h - fill * dc, i, dc));
                ups.push((h + cut * dc, i, dc));
            }
            lows.sort_by(|a, b| b.0.total_cmp(&a.0));
            ups.sort_by(|a, b| a.0.total_cmp(&b.0));
            if let (Some(l), Some(u)) = (lows.first(), ups.first()) {
                println!(
                    "  limits here (fill {fill:.2}, cut {cut:.2} from the slope at the point, distances from the core edge): highest lower bound {:.1} from seg {} (strip {}, {:.0} m away); lowest upper bound {:.1} from seg {} (strip {}, {:.0} m away); lower - upper = {:.1} m",
                    l.0,
                    l.1,
                    segs[l.1].strip,
                    l.2,
                    u.0,
                    u.1,
                    segs[u.1].strip,
                    u.2,
                    l.0 - u.0
                );
            }
        }
        for (name, d) in [("along", dir_here), ("across", (dir_here.1, -dir_here.0))] {
            let pts: Vec<(f64, f64)> = (-8..=8)
                .map(|k| (x + d.0 * 5.0 * f64::from(k), y + d.1 * 5.0 * f64::from(k)))
                .collect();
            let b = pts
                .iter()
                .map(|q| format!("{:.0}", base.sample(q.0, q.1).height))
                .collect::<Vec<_>>()
                .join(" ");
            let f = pts
                .iter()
                .map(|q| format!("{:.0}", hm.sample(q.0, q.1).height))
                .collect::<Vec<_>>()
                .join(" ");
            println!("  section {name} the nearest segment, -40..+40 m every 5 m: base {b}");
            println!("  section {name}                                              finished {f}");
        }
    };
    if let Some(p) = pieces
        .iter()
        .filter(|p| p.state == DriveState::NotDrivable)
        .max_by(|a, b| a.grade.total_cmp(&b.grade))
    {
        println!(
            "steepest not-drivable piece: grade {:.0}% fall {:.0}% len {:.1}",
            p.grade * 100.0,
            p.cross_fall * 100.0,
            len(p)
        );
        inspect(
            "steepest not-drivable piece",
            (p.start.0 + p.end.0) / 2.0,
            (p.start.1 + p.end.1) / 2.0,
        );
    }
    if let Some(p) = pieces
        .iter()
        .filter(|p| p.state == DriveState::NotDrivable)
        .max_by(|a, b| a.cross_fall.total_cmp(&b.cross_fall))
    {
        println!(
            "largest cross fall of a not-drivable piece: fall {:.0}% grade {:.0}% len {:.1}",
            p.cross_fall * 100.0,
            p.grade * 100.0,
            len(p)
        );
        inspect(
            "largest cross fall",
            (p.start.0 + p.end.0) / 2.0,
            (p.start.1 + p.end.1) / 2.0,
        );
    }
    if let Some(e) = profiles
        .excesses
        .iter()
        .filter(|e| e.kind == naves_core::profile::GradeExcessKind::Grade)
        .max_by(|a, b| a.grade.abs().total_cmp(&b.grade.abs()))
    {
        println!(
            "largest road_grade: {:.0}% over limit {:.0}%",
            e.grade * 100.0,
            e.limit * 100.0
        );
        inspect("largest road_grade", e.at.0, e.at.1);
    }
    if let Some(g) = net.gaps.iter().max_by(|a, b| a.gap_m.total_cmp(&b.gap_m)) {
        println!(
            "largest road_gap: stretch {} gap {:.1} m heading error {:.1} deg at ({:.1},{:.1})",
            g.stretch, g.gap_m, g.heading_error_deg, g.at.0, g.at.1
        );
        if let Some(st) = graph.stretches.iter().find(|s| s.id == g.stretch) {
            let pl: f64 = st
                .points
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                .sum();
            println!(
                "  stretch {:?} drivable {} bridge {} tunnel {} {} points, {:.1} m long, from ({:.1},{:.1}) to ({:.1},{:.1})",
                st.family,
                st.drivable,
                st.bridge,
                st.tunnel,
                st.points.len(),
                pl,
                st.points[0].0,
                st.points[0].1,
                st.points[st.points.len() - 1].0,
                st.points[st.points.len() - 1].1
            );
        }
        let placed: Vec<&naves_core::roadplace::PlacedRoad> = net
            .roads
            .iter()
            .filter(|r| r.slot.stretch == g.stretch)
            .collect();
        println!("  placed objects on it: {}", placed.len());
        for r in placed.iter().take(12) {
            println!(
                "  object {:?} {} from ({:.1},{:.1}) to ({:.1},{:.1})",
                r.kind,
                r.model.rsplit('\\').next().unwrap_or(""),
                r.start.x,
                r.start.y,
                r.end.x,
                r.end.y
            );
        }
        inspect("largest road_gap", g.at.0, g.at.1);
    }
    if let Some(c) = conformed
        .conflicts
        .iter()
        .max_by(|a, b| a.height_difference_m.total_cmp(&b.height_difference_m))
    {
        println!("largest road_conflict: {:.1} m", c.height_difference_m);
        inspect("largest road_conflict", c.at.0, c.at.1);
    }
    if let Ok(list) = std::env::var("INSPECT") {
        for item in list.split(';').filter(|s| !s.is_empty()) {
            let mut it = item
                .split(',')
                .map(|v| v.trim().parse::<f64>().expect("number"));
            if let (Some(x), Some(y)) = (it.next(), it.next()) {
                inspect("requested", x, y);
            }
        }
    }

    // ---- strips on request: STRIP=1027,983 prints every joint
    if let Ok(list) = std::env::var("STRIP") {
        for item in list.split(',').filter(|s| !s.is_empty()) {
            let si: usize = item.trim().parse().expect("strip index");
            let st = &strips[si];
            println!(
                "\nSTRIP {si}: {} joints, half width {:.1}, rank {}, first slot {:?}, last slot {:?}",
                st.joints.len(),
                st.half_width,
                st.rank,
                st.slots.first().map(|s| &net.roads[*s].slot.stretch),
                st.slots.last().map(|s| &net.roads[*s].slot.stretch)
            );
            println!(
                "  joint along | x y | planned | base | finished | planned-base | next grade % | flags"
            );
            let mut along = 0.0;
            for (i, j) in st.joints.iter().enumerate() {
                let next = st.joints.get(i + 1);
                let g = next.map(|n| (n.2 - j.2) / (n.0 - j.0).hypot(n.1 - j.1).max(0.5) * 100.0);
                println!(
                    "  {i:3} {along:7.1} | {:7.1} {:7.1} | {:7.2} | {:7.2} | {:7.2} | {:7.2} | {} | {}{}",
                    j.0,
                    j.1,
                    j.2,
                    base.sample(j.0, j.1).height,
                    hm.sample(j.0, j.1).height,
                    j.2 - f64::from(base.sample(j.0, j.1).height),
                    g.map_or("-".to_string(), |g| format!("{g:.0}")),
                    if st.bridge.get(i).copied().unwrap_or(false) {
                        "bridge "
                    } else {
                        ""
                    },
                    if st.junction.get(i).copied().unwrap_or(false) {
                        "junction"
                    } else {
                        ""
                    }
                );
                if let Some(n) = next {
                    along += (n.0 - j.0).hypot(n.1 - j.1);
                }
            }
        }
    }

    // spans between two held joints that the per-chain solve of before the height solve turned into a straight ramp at the first (aim) grade
    // limit: by the lowest limit of the span (the rule before 2026-11-13's fix) and by the mean by length
    {
        let (mut old_n, mut old_len, mut new_n, mut new_len) = (0, 0.0, 0, 0.0);
        let mut spans = 0;
        for st in strips {
            let holds = chain_holds(&net, &st.slots, f64::from(base.cell_m), &junctions, &base);
            let held: Vec<usize> = holds
                .iter()
                .enumerate()
                .filter(|(_, (_, h))| h.is_some())
                .map(|(i, _)| i)
                .collect();
            for pair in held.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if b <= a + 1 {
                    continue;
                }
                spans += 1;
                let aim = grade_aim(net.roads[st.slots[a]].family);
                let (mut run, mut weighted, mut min_factor) = (0.0, 0.0, 1.0_f64);
                for k in a..b {
                    let (p, q) = (st.joints[k], st.joints[k + 1]);
                    let length = (q.0 - p.0).hypot(q.1 - p.1).max(0.5);
                    let road = &net.roads[st.slots[k]];
                    let turn = (road.end.heading - road.start.heading + std::f64::consts::PI)
                        .rem_euclid(std::f64::consts::TAU)
                        - std::f64::consts::PI;
                    let mut factor = 1.0;
                    if turn.abs() > 0.001 {
                        let chord = (road.end.x - road.start.x).hypot(road.end.y - road.start.y);
                        let radius = chord / (2.0 * (turn.abs() / 2.0).sin());
                        factor = ((radius - road.width / 2.0) / radius).max(0.5);
                    }
                    min_factor = min_factor.min(factor);
                    run += length;
                    weighted += factor * length;
                }
                let (ha, hb) = (
                    holds[a].1.map_or(0.0, |h| h.height),
                    holds[b].1.map_or(0.0, |h| h.height),
                );
                let required = (hb - ha).abs() / run;
                if required >= 0.8 * aim * min_factor {
                    old_n += 1;
                    old_len += run;
                }
                if required >= 0.8 * aim * weighted / run {
                    new_n += 1;
                    new_len += run;
                }
            }
        }
        println!(
            "RAMPSPANS spans {spans}; straight at the aim by the lowest limit {old_n} ({:.1} km), by the mean limit {new_n} ({:.1} km)",
            old_len / 1000.0,
            new_len / 1000.0
        );
    }

    // ---- DIAG=x,y,r: everything about the roads, junctions and ground near a place
    if let Ok(spec) = std::env::var("DIAG") {
        let v: Vec<f64> = spec
            .split(',')
            .map(|v| v.trim().parse().expect("number"))
            .collect();
        let (cx, cy, r) = (v[0], v[1], v.get(2).copied().unwrap_or(60.0));
        let h_of = |m: &Heightmap, p: (f64, f64)| f64::from(m.sample(p.0, p.1).height);
        println!("\nDIAG at ({cx},{cy}) radius {r}");
        let near = |poly: &[(f64, f64)], rr: f64| {
            poly.windows(2)
                .any(|w| seg_dist((cx, cy), w[0], w[1]).0 <= rr)
        };
        for f in features.iter().filter(|f| near(&f.points, r)) {
            let tags = ways.ways.iter().find(|w| w.id == f.way_id).map(|w| &w.tags);
            println!(
                "DIAG feature {} way {} {:?} tags {tags:?}",
                f.id, f.way_id, f.kind
            );
            let first = f.points.first().copied().unwrap_or((0.0, 0.0));
            let last = f.points.last().copied().unwrap_or((0.0, 0.0));
            println!(
                "  {} points, nodes {:?}..{:?}, ({:.0},{:.0}) to ({:.0},{:.0}), base {:.1} to {:.1}",
                f.points.len(),
                f.nodes.first(),
                f.nodes.last(),
                first.0,
                first.1,
                last.0,
                last.1,
                h_of(&base, first),
                h_of(&base, last)
            );
            for (i, pt) in f.points.iter().enumerate() {
                println!(
                    "    node {} ({:.0},{:.0}) base {:.1}",
                    f.nodes[i],
                    pt.0,
                    pt.1,
                    h_of(&base, *pt)
                );
            }
        }
        for (si, st) in strips.iter().enumerate() {
            if !st.joints.iter().any(|j| (j.0 - cx).hypot(j.1 - cy) <= r) {
                continue;
            }
            let stretch = st.slots.first().map(|s| net.roads[*s].slot.stretch.clone());
            println!(
                "DIAG strip {si} stretch {stretch:?} family {:?} rank {} joints {}",
                st.slots.first().map(|s| net.roads[*s].family),
                st.rank,
                st.joints.len()
            );
            let holds = chain_holds(&net, &st.slots, f64::from(base.cell_m), &junctions, &base);
            for (i, (at, hold)) in holds.iter().enumerate() {
                if let Some(h) = hold {
                    println!(
                        "  HOLD joint {i} ({:.0},{:.0}) {:?} junction {} height {:.2}",
                        at.0, at.1, h.rule, h.junction, h.height
                    );
                }
            }
            // the ways under the joints of the chain
            let mut chain_ways: BTreeMap<i64, usize> = BTreeMap::new();
            for j in &st.joints {
                for f in &features {
                    if f.points
                        .windows(2)
                        .any(|w| seg_dist((j.0, j.1), w[0], w[1]).0 < 4.0)
                    {
                        *chain_ways.entry(f.way_id).or_default() += 1;
                    }
                }
            }
            for (way, n) in &chain_ways {
                let w = ways.ways.iter().find(|w| w.id == *way);
                let kind = features.iter().find(|f| f.way_id == *way).map(|f| &f.kind);
                println!(
                    "  CHAINWAY {way} ({n} joints within 4 m) {kind:?} tags {:?}",
                    w.map(|w| &w.tags)
                );
            }
            // the spans between two held joints (the per-chain solve of before the height solve treated each as a ramp)
            let held: Vec<usize> = holds
                .iter()
                .enumerate()
                .filter(|(_, (_, h))| h.is_some())
                .map(|(i, _)| i)
                .collect();
            for pair in held.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let (ha, hb) = (
                    holds[a].1.map_or(0.0, |h| h.height),
                    holds[b].1.map_or(0.0, |h| h.height),
                );
                let mut run = 0.0;
                let mut min_factor = 1.0_f64;
                let mut tightest = (0, f64::MAX);
                for k in a..b {
                    let (p, q) = (st.joints[k], st.joints[k + 1]);
                    run += (q.0 - p.0).hypot(q.1 - p.1).max(0.5);
                    let road = &net.roads[st.slots[k]];
                    let turn = (road.end.heading - road.start.heading + std::f64::consts::PI)
                        .rem_euclid(std::f64::consts::TAU)
                        - std::f64::consts::PI;
                    if turn.abs() > 0.001 {
                        let chord = (road.end.x - road.start.x).hypot(road.end.y - road.start.y);
                        let radius = chord / (2.0 * (turn.abs() / 2.0).sin());
                        let factor = ((radius - road.width / 2.0) / radius).max(0.5);
                        if factor < min_factor {
                            min_factor = factor;
                        }
                        if radius < tightest.1 {
                            tightest = (k, radius);
                        }
                    }
                }
                let required = (hb - ha).abs() / run.max(0.5);
                let aim = grade_aim(net.roads[st.slots[a]].family);
                let ceil = naves_core::limits::grade_ceiling(net.roads[st.slots[a]].family);
                println!(
                    "  SPAN joints {a}-{b}: {ha:.2} to {hb:.2}, run {run:.0} m, required grade {:.3}; smallest bend radius {:.0} m at piece {} (factor {min_factor:.2})",
                    required, tightest.1, tightest.0
                );
                for base_grade in [aim, f64::midpoint(aim, ceil), ceil] {
                    let limit = base_grade * min_factor;
                    println!(
                        "    base grade {base_grade:.3}: span limit {limit:.3}, required/limit {:.2}, tight (>= 0.8) {}, infeasible {}",
                        required / limit,
                        required >= 0.8 * limit,
                        required > limit
                    );
                }
            }
            println!("  i | x y | planned | base | finished | planned-base | flags | side slope");
            for (i, j) in st.joints.iter().enumerate() {
                println!(
                    "  {i:3} | {:7.1} {:7.1} | {:7.2} | {:7.2} | {:7.2} | {:7.2} | {}{} | {:.2}",
                    j.0,
                    j.1,
                    j.2,
                    h_of(&base, (j.0, j.1)),
                    h_of(hm, (j.0, j.1)),
                    j.2 - h_of(&base, (j.0, j.1)),
                    if st.bridge.get(i).copied().unwrap_or(false) {
                        "bridge "
                    } else {
                        ""
                    },
                    if st.junction.get(i).copied().unwrap_or(false) {
                        "junction"
                    } else {
                        ""
                    },
                    st.side_slope.get(i).copied().unwrap_or(0.0)
                );
            }
        }
        for (ji, j) in junctions.points.iter().enumerate() {
            if (j.at.0 - cx).hypot(j.at.1 - cy) <= r + 400.0 {
                println!(
                    "DIAG junction {ji} at ({:.0},{:.0}) {:?} ground {:.2} height {:.2} (moved {:.2}) rank {} stretches {:?}, {:.0} m away",
                    j.at.0,
                    j.at.1,
                    j.kind,
                    j.ground,
                    j.height,
                    j.height - j.ground,
                    j.rank,
                    j.stretches,
                    (j.at.0 - cx).hypot(j.at.1 - cy)
                );
            }
        }
        for (li, l) in junctions.links.iter().enumerate() {
            let (a, b) = (&junctions.points[l.a], &junctions.points[l.b]);
            if (a.at.0 - cx).hypot(a.at.1 - cy) <= r + 400.0
                || (b.at.0 - cx).hypot(b.at.1 - cy) <= r + 400.0
            {
                println!(
                    "DIAG link {li}: junction {} - {} length {:.0} ceiling {:.2} height difference {:.2}",
                    l.a,
                    l.b,
                    l.length,
                    l.ceiling,
                    (a.height - b.height).abs()
                );
            }
        }
        println!(
            "DIAG ground along x (y = {cy}) and along y (x = {cx}), base every 10 m, -100..100:"
        );
        for (name, dir) in [("across x", (1.0, 0.0)), ("across y", (0.0, 1.0))] {
            let row: Vec<String> = (-10..=10)
                .map(|k| {
                    let t = f64::from(k) * 10.0;
                    format!("{:.0}", h_of(&base, (cx + dir.0 * t, cy + dir.1 * t)))
                })
                .collect();
            println!("  {name}: {}", row.join(" "));
        }
        let (mut lo, mut hi, mut step, mut nan) = (f64::MAX, f64::MIN, 0.0_f64, 0);
        let cell = f64::from(base.cell_m);
        let mut t = -50.0;
        while t <= 50.0 {
            let mut u = -50.0;
            while u <= 50.0 {
                let h = h_of(&base, (cx + t, cy + u));
                if h.is_nan() {
                    nan += 1;
                } else {
                    lo = lo.min(h);
                    hi = hi.max(h);
                }
                step = step.max((h - h_of(&base, (cx + t + cell, cy + u))).abs());
                step = step.max((h - h_of(&base, (cx + t, cy + u + cell))).abs());
                u += cell;
            }
            t += cell;
        }
        println!(
            "DIAG base within 50 m: min {lo:.1} max {hi:.1}, largest step between neighbouring cells {step:.1} m, NaN {nan}, cell {cell} m"
        );
        // the DEM itself: raw samples every 10 m through the centre
        for (name, dir) in [("DEM along x", (1.0, 0.0)), ("DEM along y", (0.0, 1.0))] {
            let row: Vec<String> = (-10..=10)
                .map(|k| {
                    let t = f64::from(k) * 10.0;
                    frame
                        .to_geo(cx + dir.0 * t, cy + dir.1 * t)
                        .ok()
                        .and_then(|(lat, lon)| dem.height(lat, lon))
                        .map_or("none".to_string(), |h| format!("{h:.0}"))
                })
                .collect();
            println!("  {name}: {}", row.join(" "));
        }
    }

    // ---- done: the criteria of the road heights plan (2026-11-13)
    println!("\n#### done");
    println!(
        "junctions {} (pieces {}, joins {}, ends on roads {}), links {}, unresolved {}",
        junctions.points.len(),
        junctions
            .points
            .iter()
            .filter(|j| j.kind == naves_core::junctions::JunctionKind::Piece)
            .count(),
        junctions
            .points
            .iter()
            .filter(|j| j.kind == naves_core::junctions::JunctionKind::Join)
            .count(),
        junctions
            .points
            .iter()
            .filter(|j| j.kind == naves_core::junctions::JunctionKind::EndOnRoad)
            .count(),
        junctions.links.len(),
        junctions.unresolved.len()
    );
    // (1) planned grade above 100 %, (2) above the hard limit without a violation near it
    let covered = |x: f64, y: f64| {
        violations.iter().any(|v| {
            matches!(v.rule, Rule::RoadGrade | Rule::RoadNotDrivable)
                && (v.at.0 - x).hypot(v.at.1 - y) <= 30.0
        })
    };
    let (mut over_100, mut over_hard, mut over_hard_unreported) = (0, 0, 0);
    let mut worst_planned = (0.0_f64, (0.0, 0.0), String::new());
    let mut causes: BTreeMap<String, usize> = BTreeMap::new();
    let net_ref = &net;
    for (strip_index, strip) in profiles.strips.iter().enumerate() {
        for (k, w) in strip.joints.windows(2).enumerate() {
            let run = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            if run < 0.5 || strip.bridge.get(k).copied().unwrap_or(false) {
                continue;
            }
            let grade = ((w[1].2 - w[0].2) / run).abs();
            let road = strip.slots.get(k).and_then(|i| net.roads.get(*i));
            if grade > worst_planned.0 {
                worst_planned = (
                    grade,
                    (w[0].0, w[0].1),
                    road.map(|r| r.slot.stretch.clone()).unwrap_or_default(),
                );
            }
            if grade > 1.0 {
                over_100 += 1;
                println!(
                    "  planned grade {:.0} % at ({:.1},{:.1}) stretch {} strip {} piece {}",
                    grade * 100.0,
                    w[0].0,
                    w[0].1,
                    road.map_or("?", |r| r.slot.stretch.as_str()),
                    strip_index,
                    k
                );
                let cause =
                    explain_piece(net_ref, strip, k, &junctions, f64::from(base.cell_m), &base);
                *causes.entry(cause).or_default() += 1;
            }
            if let Some(road) = road
                && grade > drive_grade(road.family)
            {
                over_hard += 1;
                if !covered(w[0].0, w[0].1) && !covered(w[1].0, w[1].1) {
                    over_hard_unreported += 1;
                    let near_excess: Vec<String> = profiles
                        .excesses
                        .iter()
                        .filter(|e| (e.at.0 - w[0].0).hypot(e.at.1 - w[0].1) <= 60.0)
                        .map(|e| {
                            format!(
                                "{:?} {:.0} % > {:.0} % at ({:.1},{:.1})",
                                e.kind,
                                e.grade * 100.0,
                                e.limit * 100.0,
                                e.at.0,
                                e.at.1
                            )
                        })
                        .collect();
                    let first_family = strip
                        .slots
                        .first()
                        .and_then(|i| net.roads.get(*i))
                        .map(|r| r.family);
                    let kinds: Vec<String> = (k.saturating_sub(2)..(k + 3).min(strip.slots.len()))
                        .filter_map(|i| {
                            let r = net.roads.get(*strip.slots.get(i)?)?;
                            let j0 = strip.joints.get(i)?;
                            let j1 = strip.joints.get(i + 1)?;
                            Some(format!(
                                "[{i}: {:?} len {:.1} run {:.1} dh {:.2} start-gap {:.1}]",
                                r.kind,
                                (r.end.x - r.start.x).hypot(r.end.y - r.start.y),
                                (j1.0 - j0.0).hypot(j1.1 - j0.1),
                                j1.2 - j0.2,
                                (r.start.x - j0.0).hypot(r.start.y - j0.1)
                            ))
                        })
                        .collect();
                    println!("      pieces {kinds:?}");
                    println!(
                        "  UNREPORTED grade {:.0} % (hard {:.0} %) at ({:.1},{:.1}) strip {strip_index} piece {k} kind {:?} family {:?} chain family {:?}; excesses within 60 m: {near_excess:?}",
                        grade * 100.0,
                        drive_grade(road.family) * 100.0,
                        w[0].0,
                        w[0].1,
                        road.kind,
                        road.family,
                        first_family
                    );
                }
            }
        }
    }
    println!("DONE 1 pieces with a planned grade above 100 %: {over_100}");
    for (cause, n) in &causes {
        println!("DONE 1 cause {n:4} {cause}");
    }
    if let Ok(v) = std::env::var("DBG_STRIP") {
        let si: usize = v.parse().unwrap();
        let st = &profiles.strips[si];
        let holds = chain_holds(&net, &st.slots, f64::from(base.cell_m), &junctions, &base);
        for (i, ((x, y), h)) in holds.iter().enumerate() {
            println!(
                "STRIP {si} joint {i} ({x:.1},{y:.1}) h {:.2} ground {:.2} {}",
                st.joints[i].2,
                base.sample(*x, *y).height,
                h.map_or(String::from("free"), |h| format!(
                    "{:?} j{} {:.2}",
                    h.rule, h.junction, h.height
                ))
            );
        }
    }
    held_pairs(&net, &profiles, &junctions, f64::from(base.cell_m), &base);
    hold_report(&net, &profiles, &junctions, f64::from(base.cell_m), &base);
    bend_report(&net, &profiles, &junctions, &base);
    println!(
        "DONE 2 pieces above the hard limit (drive_grade): {over_hard}, of them without a road_grade or road_not_drivable violation within 30 m: {over_hard_unreported}"
    );
    println!(
        "steepest planned piece {:.0} % at ({:.1},{:.1}) stretch {}",
        worst_planned.0 * 100.0,
        worst_planned.1.0,
        worst_planned.1.1,
        worst_planned.2
    );
    // (3) the junction's own height against its ground median, and what the profile has there
    let mut from_ground: Vec<f64> = junctions
        .points
        .iter()
        .map(|j| (j.height - j.ground).abs())
        .collect();
    println!(
        "DONE 3 junction height from its ground median: p50 {:.2} p90 {:.2} max {:.2} m",
        pct(&mut from_ground, 0.5),
        pct(&mut from_ground, 0.9),
        pct(&mut from_ground, 1.0)
    );
    let mut planned: Vec<f64> = Vec::new();
    for j in &junctions.points {
        let nearest = profiles
            .strips
            .iter()
            .flat_map(|s| s.joints.iter())
            .map(|q| ((q.0 - j.at.0).hypot(q.1 - j.at.1), q.2))
            .filter(|(d, _)| *d <= j.patch_m + HOLD_M)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, height)) = nearest {
            planned.push((height - j.ground).abs());
            if (height - j.ground).abs() > 3.0 {
                println!(
                    "  junction at ({:.1},{:.1}) {:?}: planned {height:.1}, ground median {:.1}, height {:.1}",
                    j.at.0, j.at.1, j.kind, j.ground, j.height
                );
            }
        }
    }
    println!(
        "planned junction height from the ground median (was p50 1.64, p90 6.80): p50 {:.2} p90 {:.2} max {:.2} m ({} junctions with a joint)",
        pct(&mut planned, 0.5),
        pct(&mut planned, 0.9),
        pct(&mut planned, 1.0),
        planned.len()
    );
    let worst_excess = profiles
        .excesses
        .iter()
        .filter(|e| e.kind == naves_core::profile::GradeExcessKind::Grade)
        .max_by(|a, b| a.grade.abs().total_cmp(&b.grade.abs()));
    println!(
        "largest road_grade excess {:.0} %{}",
        worst_excess.map_or(0.0, |e| e.grade.abs() * 100.0),
        worst_excess.map_or(String::new(), |e| format!(
            " at ({:.1},{:.1})",
            e.at.0, e.at.1
        ))
    );

    // ---- cost
    let hwm = std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("VmHWM"))
        .unwrap_or("")
        .to_string();
    println!(
        "\nCOST size {} wall {:.1} s (to the end of the analysis), {hwm}",
        base.size,
        t0.elapsed().as_secs_f64()
    );
}

/// The height solve the run measures: the build's per-joint solve, or its grid solve (`NAVES_HEIGHT_SOLVE`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Solve {
    /// A height per road joint, and the terrain shaped to it: the build's default.
    Joints,
    /// The heights of the terrain vertices around the roads, solved as one (`[roads] height_solve = "grid"`).
    Grid,
}

impl Solve {
    /// How the output names the solve.
    fn id(self) -> &'static str {
        match self {
            Solve::Joints => "joints",
            Solve::Grid => "grid",
        }
    }
}

/// The height solve `NAVES_HEIGHT_SOLVE` asks for: `joints` (the default) or `grid`; anything else ends the run.
fn solve_from_env() -> Solve {
    match std::env::var("NAVES_HEIGHT_SOLVE") {
        Ok(name) if name == "grid" => Solve::Grid,
        Ok(name) if name == "joints" => Solve::Joints,
        Err(std::env::VarError::NotPresent) => Solve::Joints,
        Ok(name) => {
            eprintln!("NAVES_HEIGHT_SOLVE={name}: give joints or grid");
            std::process::exit(2);
        }
        Err(error) => {
            eprintln!("NAVES_HEIGHT_SOLVE: {error}: give joints or grid");
            std::process::exit(2);
        }
    }
}

/// The grid height solve of the placed network, as the build's `generate::solved_grid` runs it: the lots' ground
/// shaped first, the heights of the terrain vertices around the roads solved as one, and the roads read back from
/// the solved terrain.
///
/// Prints the size of the program, what every rule gave way on and the ten largest findings (`GRIDSOLVE`), and
/// returns the terrain, that solve's profiles and the level of every solved deck.
///
/// The build hands the solve the ground the user edited as held and Náves' water surfaces, which this run has
/// neither of: nothing is held, and no water is given to the solve.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per part of the network, as the build has it"
)]
fn grid_solve(
    base: &Heightmap,
    net: &naves_core::roadplace::PlacedNetwork,
    graph: &naves_core::roadnet::RoadGraph,
    profiles: &Profiles,
    junctions: &Junctions,
    lot_patches: &[AreaPatch],
    spans: &[BridgeSpan],
    catalog: &naves_core::catalog::PieceCatalog,
) -> (Conformed, Profiles, BTreeMap<String, f64>) {
    let started = Instant::now();
    // the lots' smooth ground, shaped with the same function the build uses for them
    let lot_shaped = if lot_patches.is_empty() {
        println!("NOTE grid: lots not shaped");
        base.clone()
    } else {
        conform_held(base, &[], &[], lot_patches, &[], &[], &[])
            .expect("the lots' ground")
            .heightmap
    };
    let crossings: Vec<GridCrossing> = naves_core::roadnet::over_crossings(graph)
        .iter()
        .filter_map(|crossing| {
            let upper = graph.stretches.get(crossing.upper)?;
            let lower = graph.stretches.get(crossing.lower)?;
            let thickness = naves_core::bridgekind::crossing_thickness(
                catalog,
                &naves_core::roadnet::BridgeOverRoad {
                    upper,
                    lower,
                    crossing,
                },
            )?;
            Some(GridCrossing {
                stretch: upper.id.clone(),
                at: crossing.at,
                thickness,
                wanted: naves_core::profile::clearance_wanted(upper, lower),
                rail: naves_core::profile::involves_rail(upper, lower),
                level: None,
            })
        })
        .collect();
    // Náves has no water surfaces yet, so the solve is given none, as in the build
    let solved = solve_grid(&GridInput {
        base: &lot_shaped,
        net,
        strips: &profiles.strips,
        held: &[],
        water_held: &[],
        junctions,
        spans,
        crossings: &crossings,
        ties: &[],
        banks: &[],
        water_level: &|_, _| None,
    })
    .expect("the grid height solve");
    let total = started.elapsed().as_secs_f64();
    let size = solved.size;
    println!(
        "GRIDSOLVE unknowns {} rows {} nonzeros {} solver {:.2} s total {total:.2} s status {} iterations {}",
        size.unknowns,
        size.rows,
        size.nonzeros,
        size.seconds,
        if size.almost_solved {
            "AlmostSolved"
        } else {
            "Solved"
        },
        size.iterations
    );
    // what the solve gave way on, per rule of the report (a grade and a grade break are one rule there)
    let mut rules: BTreeMap<&'static str, (usize, f64)> = BTreeMap::new();
    for finding in &solved.findings {
        let entry = rules.entry(finding.rule.id()).or_insert((0, 0.0));
        entry.0 += 1;
        entry.1 = entry.1.max(finding.amount);
    }
    for (rule, (findings, max)) in &rules {
        println!("GRIDSOLVE rule {rule} findings {findings} max {max:.3}");
    }
    let mut worst: Vec<&GridFinding> = solved.findings.iter().collect();
    worst.sort_by(|a, b| {
        b.amount
            .total_cmp(&a.amount)
            .then(a.at.0.total_cmp(&b.at.0))
            .then(a.at.1.total_cmp(&b.at.1))
    });
    for finding in worst.iter().take(10) {
        println!(
            "GRIDSOLVE worst {} at ({:.0}, {:.0}) amount {:.3} road {}",
            finding.rule.id(),
            finding.at.0,
            finding.at.1,
            finding.amount,
            finding.road.as_deref().unwrap_or("-")
        );
    }
    let mut max_cut = 0.0_f32;
    let mut max_fill = 0.0_f32;
    for (shaped, ground) in solved.heightmap.h.iter().zip(&base.h) {
        max_cut = max_cut.max(ground - shaped);
        max_fill = max_fill.max(shaped - ground);
    }
    let conformed = Conformed {
        max_cut_m: max_cut,
        max_fill_m: max_fill,
        heightmap: solved.heightmap,
        // the solve reports what it could not keep as findings, not as conflicts; nothing is capped for it, and
        // neither what is buried under a deck nor a post that floats is measured for it yet
        conflicts: Vec::new(),
        capped: Vec::new(),
        buried: Vec::new(),
        floating: Vec::new(),
    };
    (conformed, solved.profiles, solved.decks)
}

/// The runs of a strip's non-bridge segments, as indices into `strip.joints`: a bridge deck is left out, and its
/// ground is not part of the road the samples are taken from.
fn strip_runs(strip: &RoadStrip) -> Vec<Vec<usize>> {
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    for k in 0..strip.joints.len().saturating_sub(1) {
        if strip.bridge.get(k).copied().unwrap_or(false) {
            if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
            continue;
        }
        run.push(k);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// One station of a run: the map point, the direction of the segment there, the road it lies on and the distance to
/// the station before it, in metres (0 for the first).
type Station = ((f64, f64), (f64, f64), usize, f64);

/// Every `step` metres along `run`, the stations the `JUDGE` figures are taken at, the end of the run included.
fn run_stations(strip: &RoadStrip, run: &[usize], step: f64) -> Vec<Station> {
    let mut segments: Vec<((f64, f64), (f64, f64), f64, usize)> = Vec::new();
    for &k in run {
        let (Some(a), Some(b)) = (strip.joints.get(k), strip.joints.get(k + 1)) else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        let Some(&road) = strip.slots.get(k) else {
            continue;
        };
        segments.push(((a.0, a.1), (b.0, b.1), length, road));
    }
    let total: f64 = segments.iter().map(|segment| segment.2).sum();
    if !(total.is_finite() && total > 0.0 && step.is_finite() && step > 0.0) {
        return Vec::new();
    }
    let mut stations: Vec<f64> = Vec::new();
    let mut along = 0.0;
    while along < total {
        stations.push(along);
        along += step;
    }
    stations.push(total);
    let mut out: Vec<Station> = Vec::new();
    let mut previous: Option<(f64, f64)> = None;
    for &station in &stations {
        let mut at = None;
        let mut from = 0.0;
        for segment in &segments {
            let end = from + segment.2;
            if station <= end + 1e-9 {
                let t = ((station - from) / segment.2).clamp(0.0, 1.0);
                let point = (
                    segment.0.0 + t * (segment.1.0 - segment.0.0),
                    segment.0.1 + t * (segment.1.1 - segment.0.1),
                );
                let direction = (
                    (segment.1.0 - segment.0.0) / segment.2,
                    (segment.1.1 - segment.0.1) / segment.2,
                );
                at = Some((point, direction, segment.3));
                break;
            }
            from = end;
        }
        let Some((point, direction, road)) = at else {
            continue;
        };
        let distance = previous.map_or(0.0, |before: (f64, f64)| {
            (point.0 - before.0).hypot(point.1 - before.1)
        });
        previous = Some(point);
        out.push((point, direction, road, distance));
    }
    out
}

/// The grade ceiling of the road `road`, as the grid solve and the checks take it: the family that sets the ceiling
/// over a joint (NaN for a road the network does not have).
fn ceiling_of(net: &naves_core::roadplace::PlacedNetwork, road: usize) -> f64 {
    net.roads
        .get(road)
        .map_or(f64::NAN, |placed| grade_ceiling(placed.family))
}

/// The stretch id of the road `road`, as the placement names it.
fn stretch_of(net: &naves_core::roadplace::PlacedNetwork, road: usize) -> String {
    net.roads
        .get(road)
        .map_or_else(|| "none".to_string(), |placed| placed.slot.stretch.clone())
}

/// How the output names the family of the road `road` (the surface, which is what the grade ceiling depends on).
fn family_of(net: &naves_core::roadplace::PlacedNetwork, road: usize) -> String {
    net.roads.get(road).map_or_else(
        || "none".to_string(),
        |placed| format!("{:?}", placed.family),
    )
}

/// The `JUDGE` block: what each solve built, measured on the terrain it handed back and the roads it read from it.
///
/// Both solves print the same block from the same code, so their numbers compare: the earthwork against the
/// original ground, and, sampled every half cell along every road that is no bridge, how far the built terrain is
/// from the original, the grade along the road against the ceiling of its family, the fall across it, and the step
/// at the ends of the named bridge decks.
fn judge(
    solve: &str,
    base: &Heightmap,
    h1: &Heightmap,
    profiles: &Profiles,
    net: &naves_core::roadplace::PlacedNetwork,
    spans: &[BridgeSpan],
    decks: &BTreeMap<String, f64>,
) {
    println!("JUDGE solve {solve}");
    // ---- earthwork: what the shaping moved, over every vertex of the grid
    let cell = f64::from(h1.cell_m);
    let square = cell * cell;
    let (mut cut, mut fill) = (0.0_f64, 0.0_f64);
    let (mut deepest, mut highest) = (0.0_f64, 0.0_f64);
    for (ground, shaped) in base.h.iter().zip(&h1.h) {
        let (ground, shaped) = (f64::from(*ground), f64::from(*shaped));
        let down = ground - shaped;
        let up = shaped - ground;
        if down > 0.0 {
            cut += down * square;
            deepest = deepest.max(down);
        }
        if up > 0.0 {
            fill += up * square;
            highest = highest.max(up);
        }
    }
    println!(
        "JUDGE earth cut_m3 {cut:.0} fill_m3 {fill:.0} deepest_cut {deepest:.2} highest_fill {highest:.2}"
    );
    // ---- the road on the ground: sampled every half cell along every run of non-bridge segments
    let step = cell * 0.5;
    let mut to_original: Vec<f64> = Vec::new();
    let mut grades: Vec<f64> = Vec::new();
    let mut over_ceiling: Vec<bool> = Vec::new();
    let mut by_family: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut leans: Vec<f64> = Vec::new();
    // the lean with where it was sampled and the road there, for the worst sites of the run
    let mut lean_sites: Vec<(f64, (f64, f64), usize)> = Vec::new();
    for strip in &profiles.strips {
        let half_width = strip.half_width;
        for run in strip_runs(strip) {
            let mut before: Option<(f64, usize)> = None;
            for &(point, direction, road, distance) in &run_stations(strip, &run, step) {
                let g1 = h1.sample_game(point.0, point.1);
                let g0 = base.sample_game(point.0, point.1);
                to_original.push((g1 - g0).abs());
                // the road's own width, across the direction of the segment the station lies on
                let normal = (-direction.1, direction.0);
                let left = h1.sample_game(
                    point.0 + half_width * normal.0,
                    point.1 + half_width * normal.1,
                );
                let right = h1.sample_game(
                    point.0 - half_width * normal.0,
                    point.1 - half_width * normal.1,
                );
                if half_width > 0.0 {
                    let lean = (left - right).abs() / (2.0 * half_width);
                    leans.push(lean);
                    lean_sites.push((lean, point, road));
                }
                if let Some((previous, previous_road)) = before
                    && distance > 0.0
                {
                    let grade = (g1 - previous).abs() / distance;
                    grades.push(grade);
                    // a pair that spans two roads (a junction piece of the through road) is held to the tighter
                    // ceiling, as the grid solve holds it
                    let ceiling = ceiling_of(net, previous_road).min(ceiling_of(net, road));
                    let over = grade.is_finite() && ceiling.is_finite() && grade > ceiling;
                    let entry = by_family.entry(family_of(net, road)).or_insert((0, 0));
                    entry.1 += 1;
                    if over {
                        entry.0 += 1;
                    }
                    over_ceiling.push(over);
                }
                before = Some((g1, road));
            }
        }
    }
    let count = to_original.len();
    let (p50, p90, p99, max) = (
        pct(&mut to_original, 0.5),
        pct(&mut to_original, 0.9),
        pct(&mut to_original, 0.99),
        pct(&mut to_original, 1.0),
    );
    println!(
        "JUDGE road_to_original |g1-g0| p50 {p50:.3} p90 {p90:.3} p99 {p99:.3} max {max:.3} n {count}"
    );
    let posts = grades.len();
    let over = over_ceiling.iter().filter(|over| **over).count();
    let (p50, p90, p99, max) = (
        pct(&mut grades, 0.5),
        pct(&mut grades, 0.9),
        pct(&mut grades, 0.99),
        pct(&mut grades, 1.0),
    );
    println!("JUDGE grade p50 {p50:.4} p90 {p90:.4} p99 {p99:.4} max {max:.4} n {posts}");
    let share = if posts == 0 {
        0.0
    } else {
        f64::from(u32::try_from(over).unwrap_or(u32::MAX))
            / f64::from(u32::try_from(posts).unwrap_or(1))
    };
    println!("JUDGE grade_over_ceiling share {share:.4}");
    for (family, (over, total)) in &by_family {
        let share = if *total == 0 {
            0.0
        } else {
            f64::from(u32::try_from(*over).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(*total).unwrap_or(1))
        };
        println!("JUDGE grade_over_ceiling_by_kind {family} share {share:.4} n {over} N {total}");
    }
    let leans_count = leans.len();
    let (p50, p90, p99, max) = (
        pct(&mut leans, 0.5),
        pct(&mut leans, 0.9),
        pct(&mut leans, 0.99),
        pct(&mut leans, 1.0),
    );
    println!("JUDGE lean p50 {p50:.4} p90 {p90:.4} p99 {p99:.4} max {max:.4} n {leans_count}");
    // where the terrain tips a road: the ten largest leans, ties in map order, so two runs list the same sites
    lean_sites.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(a.1.0.total_cmp(&b.1.0))
            .then(a.1.1.total_cmp(&b.1.1))
    });
    for (lean, (x, y), road) in lean_sites.iter().take(10) {
        println!(
            "JUDGE lean_worst at ({x:.0}, {y:.0}) lean {lean:.4} road {}",
            stretch_of(net, *road)
        );
    }
    let steep = lean_sites
        .iter()
        .filter(|(lean, _, _)| *lean > 0.10)
        .count();
    let share = if leans_count == 0 {
        0.0
    } else {
        f64::from(u32::try_from(steep).unwrap_or(u32::MAX))
            / f64::from(u32::try_from(leans_count).unwrap_or(1))
    };
    println!("JUDGE lean_over_0.10 share {share:.4}");
    // ---- the named bridge sites: the step from the deck's end onto the ground the terrain gives
    for way in BRIDGE_WAYS {
        let mut found = false;
        for (n, span) in spans.iter().enumerate() {
            if !naves_core::roadnet::stretch_ways(&span.stretch).contains(&way) {
                continue;
            }
            found = true;
            // a solved deck is one level for the whole stretch; without one the span's own ports hold it
            let deck = decks.get(&span.stretch).copied();
            let first = deck.unwrap_or(span.first.2) - h1.sample_game(span.first.0, span.first.1);
            let second =
                deck.unwrap_or(span.second.2) - h1.sample_game(span.second.0, span.second.1);
            println!(
                "JUDGE bridge {way} span {n} end_step_first {first:.2} end_step_second {second:.2}"
            );
        }
        if !found {
            println!("JUDGE bridge {way} none");
        }
    }
    if let Ok(path) = std::env::var("HEIGHTMAP_DUMP") {
        let mut bytes = Vec::with_capacity(h1.h.len().saturating_mul(4));
        for height in &h1.h {
            bytes.extend_from_slice(&height.to_le_bytes());
        }
        std::fs::write(&path, &bytes).expect("the heightmap dump");
        eprintln!(
            "JUDGE dump {path}: {} vertices, {} bytes",
            h1.h.len(),
            bytes.len()
        );
    }
}

/// The OpenStreetMap ways whose bridge sites the run reports: the sites the in-game check photographs.
const BRIDGE_WAYS: [i64; 7] = [
    39_674_984,
    48_450_084,
    240_795_460,
    74_208_396,
    299_428_041,
    286_196_692,
    130_657_216,
];

/// The held joints of a strip within 50 m along the chain of piece `k`, printed, and the cause of a steep piece:
/// the rules and junctions of the held joints on both sides and what `find_junctions` knows of the pair.
fn explain_piece(
    net: &naves_core::roadplace::PlacedNetwork,
    strip: &RoadStrip,
    k: usize,
    junctions: &naves_core::junctions::Junctions,
    cell: f64,
    ground: &Heightmap,
) -> String {
    let holds = chain_holds(net, &strip.slots, cell, junctions, ground);
    let mut along = vec![0.0];
    for w in strip.joints.windows(2) {
        let last = along.last().copied().unwrap_or(0.0);
        along.push(last + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
    }
    let here = along.get(k).copied().unwrap_or(0.0);
    for (i, ((x, y), hold)) in holds.iter().enumerate() {
        let d = along.get(i).copied().unwrap_or(0.0) - here;
        if d.abs() <= 120.0 && hold.is_none() {
            println!(
                "      joint {i} at {d:+.1} m ({x:.1},{y:.1}) free, joint height {:.2} ground {:.2}",
                strip.joints.get(i).map_or(0.0, |q| q.2),
                ground.sample(*x, *y).height
            );
        }
        if d.abs() <= 120.0
            && let Some(h) = hold
        {
            let j = &junctions.points[h.junction];
            println!(
                "      joint {i} at {d:+.1} m ({x:.1},{y:.1}) height {:.2} (joint height {:.2}): {:?} junction {} {:?} at ({:.1},{:.1}) ground {:.2}",
                h.height,
                strip.joints.get(i).map_or(0.0, |q| q.2),
                h.rule,
                h.junction,
                j.kind,
                j.at.0,
                j.at.1,
                j.ground
            );
        }
    }
    let before = (0..=k)
        .rev()
        .find_map(|i| holds.get(i).and_then(|(_, h)| h.map(|h| (i, h))));
    let after =
        (k + 1..holds.len()).find_map(|i| holds.get(i).and_then(|(_, h)| h.map(|h| (i, h))));
    let deck = strip.bridge.iter().any(|b| *b);
    let state = match (before, after) {
        (Some((i, a)), Some((m, b))) => {
            let gap = along.get(m).copied().unwrap_or(0.0) - along.get(i).copied().unwrap_or(0.0);
            let rise = (a.height - b.height).abs();
            if a.junction == b.junction {
                format!("{:?}/{:?} same junction", a.rule, b.rule)
            } else {
                let link = junctions.links.iter().position(|l| {
                    (l.a, l.b) == (a.junction.min(b.junction), a.junction.max(b.junction))
                });
                match link {
                    None => format!("{:?}/{:?} different junctions, no link", a.rule, b.rule),
                    Some(li) => {
                        let l = &junctions.links[li];
                        format!(
                            "{:?}/{:?} link {} (unresolved {}): rise {rise:.1} m over {gap:.0} m held-to-held, link length {:.0} m ceiling {:.2}",
                            a.rule,
                            b.rule,
                            li,
                            junctions.unresolved.contains(&li),
                            l.length,
                            l.ceiling
                        )
                    }
                }
            }
        }
        (None, None) => "no held joint on the chain".to_string(),
        _ => "held joint on one side only".to_string(),
    };
    let _ = deck;
    // the key groups by what matters, not by numbers
    state
        .split(" link ")
        .next()
        .unwrap_or("")
        .split(": rise")
        .next()
        .unwrap_or("")
        .to_string()
        + if state.contains(" link ") {
            if state.contains("(unresolved true)") {
                " [link, unresolved]"
            } else {
                " [link]"
            }
        } else {
            ""
        }
}

/// The invariant of the heights: for any two consecutive held joints of a chain that take their heights from
/// different junctions, a link between those junctions exists, and unless it is unresolved the grade between the
/// two heights, over the distance along the chain, is within the link's ceiling. Prints the pairs that break it.
fn held_pairs(
    net: &naves_core::roadplace::PlacedNetwork,
    profiles: &naves_core::profile::Profiles,
    junctions: &naves_core::junctions::Junctions,
    cell: f64,
    ground: &Heightmap,
) {
    let (mut pairs, mut no_link, mut over) = (0, 0, 0);
    for (si, strip) in profiles.strips.iter().enumerate() {
        let holds = chain_holds(net, &strip.slots, cell, junctions, ground);
        let mut along = vec![0.0];
        for w in strip.joints.windows(2) {
            let last = along.last().copied().unwrap_or(0.0);
            along.push(last + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
        }
        let mut previous: Option<(usize, naves_core::profile::Hold)> = None;
        for (i, (_, hold)) in holds.iter().enumerate() {
            let Some(h) = hold else { continue };
            if let Some((pi, p)) = previous
                && p.junction != h.junction
            {
                pairs += 1;
                let key = (p.junction.min(h.junction), p.junction.max(h.junction));
                let distance0 = (along[i] - along[pi]).max(1.0);
                let link = junctions
                    .links
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| (l.a, l.b) == key)
                    .min_by(|x, y| {
                        (x.1.length - distance0)
                            .abs()
                            .total_cmp(&(y.1.length - distance0).abs())
                    });
                let distance = (along[i] - along[pi]).max(0.5);
                match link {
                    None => {
                        no_link += 1;
                        println!(
                            "  PAIR no link: strip {si} joints {pi}-{i} junctions {} and {} ({:?}/{:?}) {distance:.0} m apart, rise {:.1} m",
                            p.junction,
                            h.junction,
                            p.rule,
                            h.rule,
                            (p.height - h.height).abs()
                        );
                    }
                    Some((li, l)) => {
                        let grade = (p.height - h.height).abs() / distance;
                        if (p.height - h.height).abs() > l.ceiling * distance + 0.011
                            && !junctions.unresolved.contains(&li)
                        {
                            over += 1;
                            println!(
                                "  PAIR over: strip {si} joints {pi}-{i} junctions {} and {} ({:?}/{:?}) grade {:.0} % over {distance:.0} m, ceiling {:.0} % (link length {:.0} m)",
                                p.junction,
                                h.junction,
                                p.rule,
                                h.rule,
                                grade * 100.0,
                                l.ceiling * 100.0,
                                l.length
                            );
                        }
                    }
                }
            }
            previous = Some((i, *h));
        }
    }
    println!(
        "DONE 1 invariant: consecutive held joints of different junctions {pairs}, without a link {no_link}, over the ceiling of a resolved link {over}"
    );
}

/// How much road the junctions hold level: the length of the runs of joints held to one junction that are
/// longer than one joint, and how many holds the check that a chain belongs to the junction removed.
fn hold_report(
    net: &naves_core::roadplace::PlacedNetwork,
    profiles: &naves_core::profile::Profiles,
    junctions: &naves_core::junctions::Junctions,
    cell: f64,
    ground: &Heightmap,
) {
    let (mut level_m, mut runs, mut held, mut unchecked) = (0.0, 0, 0, 0);
    for strip in &profiles.strips {
        let holds = chain_holds(net, &strip.slots, cell, junctions, ground);
        held += holds.iter().filter(|(_, h)| h.is_some()).count();
        unchecked += chain_holds_unchecked(net, &strip.slots, cell, junctions, ground)
            .iter()
            .filter(|(_, h)| h.is_some())
            .count();
        let mut start: Option<(usize, usize)> = None;
        for i in 0..=holds.len() {
            let here = holds.get(i).and_then(|(_, h)| h.map(|h| h.junction));
            match (start, here) {
                (Some((_, j)), Some(h)) if j == h => {}
                (Some((first, _)), _) => {
                    if i - 1 > first {
                        runs += 1;
                        level_m += (first..i - 1)
                            .map(|k| {
                                let (a, b) = (holds[k].0, holds[k + 1].0);
                                (b.0 - a.0).hypot(b.1 - a.1)
                            })
                            .sum::<f64>();
                    }
                    start = here.map(|h| (i, h));
                }
                (None, Some(h)) => start = Some((i, h)),
                (None, None) => {}
            }
        }
    }
    println!(
        "DONE held: {held} joints held to junctions; {runs} runs of more than one joint, {:.0} m of road held level; the check that a chain belongs to the junction removed {} holds (without it {unchecked})",
        level_m,
        unchecked - held
    );
}

/// Part 3 of the junction heights measurement: where the vertical-bend findings lie against the held joints, and
/// how far each junction height along a through chain would have to move to keep the minimum vertical radius.
///
/// The estimate: a run of joints held to one junction, on a chain that has a held run of another junction before
/// and after it, is at station `s` (the mean of its joints') at height `h`; its neighbours are at `s1`, `h1` and
/// `s2`, `h2`. The straight line through the neighbours has the height `h*` at `s`; the change of grade at `s`
/// may be at most `(d1 + d2) / 2 / R` per metre of run (`R` the minimum vertical radius of the road's family,
/// the same measure as the finding), which allows `h` to differ from `h*` by `(d1 + d2) / 2 / R / (1/d1 + 1/d2)`.
/// The move needed is the distance beyond that. The neighbours are not moved, so it is an upper bound on what
/// moving both would take.
fn bend_report(
    net: &naves_core::roadplace::PlacedNetwork,
    profiles: &naves_core::profile::Profiles,
    junctions: &naves_core::junctions::Junctions,
    base: &Heightmap,
) {
    let cell = f64::from(base.cell_m);
    let mut all_holds = Vec::new();
    for strip in &profiles.strips {
        all_holds.push(chain_holds(net, &strip.slots, cell, junctions, base));
    }
    // the bends by where they lie
    let (mut at_held, mut near_held, mut elsewhere, mut unmatched) = (0, 0, 0, 0);
    let mut bends = 0;
    for e in &profiles.excesses {
        if e.kind != naves_core::profile::GradeExcessKind::VerticalBend {
            continue;
        }
        bends += 1;
        let found = profiles
            .strips
            .iter()
            .zip(&all_holds)
            .find_map(|(strip, holds)| {
                strip
                    .joints
                    .iter()
                    .position(|q| (q.0 - e.at.0).abs() < 1e-6 && (q.1 - e.at.1).abs() < 1e-6)
                    .map(|i| (i, holds))
            });
        match found {
            None => unmatched += 1,
            Some((i, holds)) => {
                let is_held = |j: usize| holds.get(j).is_some_and(|(_, h)| h.is_some());
                if is_held(i) {
                    at_held += 1;
                } else if is_held(i + 1) || i.checked_sub(1).is_some_and(is_held) {
                    near_held += 1;
                } else {
                    elsewhere += 1;
                }
            }
        }
    }
    println!(
        "DONE bends: {bends} vertical-bend findings; at a held joint {at_held}, next to one {near_held}, elsewhere {elsewhere}, position not matched to a joint (bridge deck) {unmatched}; grade findings {}",
        profiles.excesses.len() - bends
    );
    // the moves
    let mut by_family: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for (strip, holds) in profiles.strips.iter().zip(&all_holds) {
        let Some(family) = strip
            .slots
            .first()
            .and_then(|i| net.roads.get(*i))
            .map(|r| r.family)
        else {
            continue;
        };
        let mut along = vec![0.0];
        for w in strip.joints.windows(2) {
            let last = along.last().copied().unwrap_or(0.0);
            along.push(last + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
        }
        // runs of joints held to one junction: (mean station, height)
        let mut runs: Vec<(usize, f64, f64)> = Vec::new();
        let mut sum = (0.0, 0usize);
        let mut current: Option<(usize, f64)> = None;
        for (i, (_, hold)) in holds.iter().enumerate() {
            match (hold, current) {
                (Some(h), Some((j, _))) if h.junction == j => {
                    sum.0 += along[i];
                    sum.1 += 1;
                }
                _ => {
                    if let Some((j, height)) = current.take() {
                        runs.push((j, sum.0 / sum.1 as f64, height));
                    }
                    if let Some(h) = hold {
                        current = Some((h.junction, h.height));
                        sum = (along[i], 1);
                    }
                }
            }
        }
        if let Some((j, height)) = current {
            runs.push((j, sum.0 / sum.1 as f64, height));
        }
        let radius = min_vertical_radius(family);
        for w in runs.windows(3) {
            let [(_, s1, h1), (_, s, h), (_, s2, h2)] = w else {
                continue;
            };
            let (d1, d2) = ((s - s1).max(0.5), (s2 - s).max(0.5));
            let straight = (h1 / d1 + h2 / d2) / (1.0 / d1 + 1.0 / d2);
            let allowed = (d1 + d2) / 2.0 / radius / (1.0 / d1 + 1.0 / d2);
            let need = ((h - straight).abs() - allowed).max(0.0);
            by_family
                .entry(format!("{family:?}"))
                .or_default()
                .push(need);
        }
    }
    let line = |name: &str, v: &mut Vec<f64>| {
        let n = v.len();
        let over = |t: f64| v.iter().filter(|x| **x > t).count();
        let (o5, o1, o2) = (over(0.5), over(1.0), over(2.0));
        println!(
            "DONE bends move needed {name:6} n {n:5}: p50 {:.2} p90 {:.2} max {:.2} m; above 0.5 m {o5}, above 1 m {o1}, above 2 m {o2}",
            pct(v, 0.5),
            pct(v, 0.9),
            pct(v, 1.0)
        );
    };
    let mut everything: Vec<f64> = by_family.values().flatten().copied().collect();
    line("all", &mut everything);
    for (family, v) in &mut by_family {
        line(family, v);
    }
}

// ======================================================================================================
// #### Shift study: how steep a ceiling lets a track lie on the ground, and what a sideways shift buys.
//
// Throwaway measurement of 2026-11-12. It works on the centre lines of the strips (the chains as placed),
// sampled every 5 m, against the original heightmap. It needs only the strips, so they can be dumped once
// (`SHIFT_DUMP=file`, after the 3 minute placing) and studied again from the dump (`SHIFT_LOAD=file`, which
// skips the placing and takes seconds). `SHIFT_ONLY=1` with `SHIFT_DUMP` studies and stops before the long
// sections. Output sections start with `####`.
// ======================================================================================================

use naves_core::catalog::Family;
use std::collections::HashMap;
use std::fmt::Write as _;

const SAMPLE_STEP_M: f64 = 5.0;
const OFFSET_STEP_M: f64 = 1.25;

#[derive(Clone)]
struct DStrip {
    fam: Family,
    drivable: bool,
    ids: Vec<String>,
    half_width: f64,
    joints: Vec<(f64, f64, f64)>,
    bridge: Vec<bool>,
    junction: Vec<bool>,
}

fn parse_family(s: &str) -> Family {
    match s {
        "Asf1" => Family::Asf1,
        "Asf2" => Family::Asf2,
        "Asf3" => Family::Asf3,
        "City" => Family::City,
        "Grav" => Family::Grav,
        _ => Family::Mud,
    }
}

fn dump_strips(path: &str, strips: &[RoadStrip], net: &naves_core::roadplace::PlacedNetwork) {
    let mut out = String::new();
    for st in strips {
        let first = &net.roads[st.slots[0]];
        let mut ids: Vec<String> = Vec::new();
        for s in &st.slots {
            let id = net.roads[*s].slot.stretch.clone();
            if ids.last() != Some(&id) {
                ids.push(id);
            }
        }
        writeln!(
            out,
            "S\t{:?}\t{}\t{}\t{}",
            first.family,
            first.drivable,
            st.half_width,
            ids.join(",")
        )
        .unwrap();
        for (i, j) in st.joints.iter().enumerate() {
            writeln!(
                out,
                "J\t{}\t{}\t{}\t{}\t{}",
                j.0,
                j.1,
                j.2,
                st.bridge.get(i).copied().unwrap_or(false),
                st.junction.get(i).copied().unwrap_or(false)
            )
            .unwrap();
        }
    }
    std::fs::write(path, out).expect("write dump");
}

/// The graph for the junction study: crossings with their live arms, and the joins without a junction piece.
fn dump_graph(
    path: &str,
    graph: &naves_core::roadnet::RoadGraph,
    net: &naves_core::roadplace::PlacedNetwork,
) {
    let mut out = String::new();
    for c in &graph.crossings {
        let arms: Vec<String> = c
            .stretches
            .iter()
            .filter_map(|i| graph.stretches.get(*i))
            .filter(|s| !s.tunnel)
            .map(|s| {
                format!(
                    "{}@{}{}",
                    s.id,
                    if s.start == c.node { 's' } else { 'e' },
                    if s.start == s.end { 'r' } else { '-' }
                )
            })
            .collect();
        writeln!(
            out,
            "C\t{}\t{}\t{}\t{}",
            c.node,
            c.point.0,
            c.point.1,
            arms.join(",")
        )
        .unwrap();
    }
    for p in &net.joins_without_junction {
        writeln!(out, "P\t{}\t{}", p.0, p.1).unwrap();
    }
    std::fs::write(path, out).expect("write graph dump");
}

fn load_strips(path: &str) -> Vec<DStrip> {
    let text = std::fs::read_to_string(path).expect("read dump");
    let mut out: Vec<DStrip> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] == "S" {
            out.push(DStrip {
                fam: parse_family(f[1]),
                drivable: f[2] == "true",
                half_width: f[3].parse().unwrap(),
                ids: f[4].split(',').map(str::to_string).collect(),
                joints: Vec::new(),
                bridge: Vec::new(),
                junction: Vec::new(),
            });
        } else if let Some(s) = out.last_mut() {
            s.joints.push((
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            ));
            s.bridge.push(f[4] == "true");
            s.junction.push(f[5] == "true");
        }
    }
    out
}

/// Copy of `profile::meeting_on`: where a point lies on one strip's surface (distance, segment, t).
fn meeting_on_d(
    strip: &DStrip,
    at: (f64, f64),
    reach: f64,
    junction_reach: f64,
) -> Option<(f64, usize, f64)> {
    let mut best: Option<(f64, usize, f64)> = None;
    for segment in 0..strip.joints.len().saturating_sub(1) {
        if strip.bridge.get(segment).copied().unwrap_or(false) {
            continue;
        }
        let (from, to) = (strip.joints[segment], strip.joints[segment + 1]);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length2 = dx * dx + dy * dy;
        let t = if length2 > 0.0 {
            (((at.0 - from.0) * dx + (at.1 - from.1) * dy) / length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let junction = strip.junction.get(segment).copied().unwrap_or(false);
        let distance = if junction {
            let (mx, my) = (
                f64::midpoint(from.0, to.0) - at.0,
                f64::midpoint(from.1, to.1) - at.1,
            );
            (mx.hypot(my) - length2.sqrt() / 2.0).max(0.0)
        } else {
            (at.0 - from.0 - t * dx).hypot(at.1 - from.1 - t * dy)
        };
        let allowed = if junction {
            junction_reach
        } else {
            strip.half_width + reach
        };
        if distance <= allowed && best.is_none_or(|(found, _, _)| distance < found) {
            best = Some((distance, segment, t));
        }
    }
    best
}

fn meeting_h(strip: &DStrip, segment: usize, t: f64) -> f64 {
    let (a, b) = (strip.joints[segment], strip.joints[segment + 1]);
    a.2 + t * (b.2 - a.2)
}

/// Copy of `profile::meeting`: the nearest earlier strip whose surface the point lies on.
fn meeting_d(strips: &[DStrip], upto: usize, at: (f64, f64)) -> Option<(usize, usize, f64)> {
    let mut best: Option<(f64, usize, usize, f64)> = None;
    for (owner, s) in strips.iter().enumerate().take(upto) {
        if let Some((d, seg, t)) = meeting_on_d(s, at, 1.0, 1.0)
            && best.is_none_or(|(found, _, _, _)| d < found)
        {
            best = Some((d, owner, seg, t));
        }
    }
    best.map(|(_, o, s, t)| (o, s, t))
}

struct Line {
    strip: usize,
    ids: Vec<String>,
    fam: Family,
    drivable: bool,
    len: f64,
    jp: Vec<(f64, f64)>,
    cs: Vec<f64>,
    jbridge: Vec<bool>,
    pts: Vec<(f64, f64)>,
    st: Vec<f64>,
    dl: Vec<f64>,
    pin: Vec<Option<f64>>,
    bground: Vec<Option<f64>>,
    owner: [Option<usize>; 2],
    nrm: Vec<(f64, f64)>,
    kappa: Vec<f64>,
}

impl Line {
    fn track(&self) -> bool {
        matches!(self.fam, Family::Grav | Family::Mud)
    }
    fn group(&self) -> String {
        match self.fam {
            Family::Grav => "Grav".into(),
            Family::Mud if self.drivable => "Mud drivable".into(),
            Family::Mud => "Mud not drivable".into(),
            f => format!("{f:?}"),
        }
    }
    fn n(&self) -> usize {
        self.pts.len()
    }
    /// Position and segment at a station along the joints' polyline.
    fn at_station(&self, s: f64) -> ((f64, f64), usize) {
        let nseg = self.jp.len() - 1;
        let seg = (self.cs.partition_point(|c| *c <= s).saturating_sub(1)).min(nseg - 1);
        let l = self.cs[seg + 1] - self.cs[seg];
        let t = if l > 0.0 {
            ((s - self.cs[seg]) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (a, b) = (self.jp[seg], self.jp[seg + 1]);
        ((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)), seg)
    }
    fn ground(&self, base: &Heightmap, i: usize, o: f64) -> f64 {
        self.bground[i].unwrap_or_else(|| {
            let p = self.shifted(i, o);
            f64::from(base.sample(p.0, p.1).height)
        })
    }
    fn shifted(&self, i: usize, o: f64) -> (f64, f64) {
        (
            self.pts[i].0 + o * self.nrm[i].0,
            self.pts[i].1 + o * self.nrm[i].1,
        )
    }
    fn length_with(&self, off: &[f64]) -> f64 {
        (1..self.n())
            .map(|i| {
                let (a, b) = (self.shifted(i - 1, off[i - 1]), self.shifted(i, off[i]));
                (b.0 - a.0).hypot(b.1 - a.1)
            })
            .sum()
    }
}

fn build_lines(strips: &[DStrip], base: &Heightmap) -> Vec<Line> {
    let cell = f64::from(base.cell_m);
    let mut lines = Vec::new();
    for (si, s) in strips.iter().enumerate() {
        if s.joints.len() < 2 {
            continue;
        }
        let jp: Vec<(f64, f64)> = s.joints.iter().map(|j| (j.0, j.1)).collect();
        let mut cs = vec![0.0];
        for w in jp.windows(2) {
            let last = *cs.last().unwrap();
            cs.push(last + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
        }
        let len = *cs.last().unwrap();
        if len < 2.0 {
            continue;
        }
        let mut line = Line {
            strip: si,
            ids: s.ids.clone(),
            fam: s.fam,
            drivable: s.drivable,
            len,
            jp,
            cs,
            jbridge: (0..s.joints.len() - 1)
                .map(|i| s.bridge.get(i).copied().unwrap_or(false))
                .collect(),
            pts: Vec::new(),
            st: Vec::new(),
            dl: Vec::new(),
            pin: Vec::new(),
            bground: Vec::new(),
            owner: [None, None],
            nrm: Vec::new(),
            kappa: Vec::new(),
        };
        let n = ((len / SAMPLE_STEP_M).round() as usize).max(1);
        let mut inside_bridge = Vec::new();
        for k in 0..=n {
            let sta = len * k as f64 / n as f64;
            let (p, seg) = line.at_station(sta);
            line.pts.push(p);
            line.st.push(sta);
            let inside =
                line.jbridge[seg] && sta > line.cs[seg] + 0.01 && sta < line.cs[seg + 1] - 0.01;
            inside_bridge.push(inside);
        }
        line.dl = line
            .pts
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .collect();
        // ground under a deck: the line between the abutments
        let g0: Vec<f64> = line
            .pts
            .iter()
            .map(|p| f64::from(base.sample(p.0, p.1).height))
            .collect();
        line.bground = vec![None; n + 1];
        let mut i = 0;
        while i <= n {
            if inside_bridge[i] {
                let a = i;
                while i <= n && inside_bridge[i] {
                    i += 1;
                }
                let b = i - 1;
                let left = a.saturating_sub(1);
                let right = (b + 1).min(n);
                for k in a..=b {
                    let f =
                        (line.st[k] - line.st[left]) / (line.st[right] - line.st[left]).max(0.1);
                    line.bground[k] = Some(g0[left] + f * (g0[right] - g0[left]));
                }
            } else {
                i += 1;
            }
        }
        // pins, as `end_joins` does it
        line.pin = vec![None; n + 1];
        for end in 0..2 {
            let (point, idx0) = if end == 0 {
                (line.jp[0], 0)
            } else {
                (line.jp[line.jp.len() - 1], n)
            };
            let Some((owner, seg, t)) = meeting_d(strips, si, point) else {
                continue;
            };
            line.owner[end] = Some(owner);
            let os = &strips[owner];
            let reach = os.half_width + 1.5 * cell;
            let _ = (seg, t);
            for step in 0..8 {
                let k = if end == 0 {
                    idx0 + step
                } else {
                    match idx0.checked_sub(step) {
                        Some(k) => k,
                        None => break,
                    }
                };
                if k > n {
                    break;
                }
                let Some((_, sg, tt)) = meeting_on_d(os, line.pts[k], reach, reach) else {
                    break;
                };
                line.pin[k] = Some(meeting_h(os, sg, tt));
            }
        }
        // normals and curvature
        for i in 0..=n {
            let (a, b) = (line.pts[i.saturating_sub(1)], line.pts[(i + 1).min(n)]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = dx.hypot(dy).max(1e-9);
            line.nrm.push((-dy / l, dx / l));
            let k = if i == 0 || i == n {
                0.0
            } else {
                let (p0, p1, p2) = (line.pts[i - 1], line.pts[i], line.pts[i + 1]);
                let h1 = (p1.1 - p0.1).atan2(p1.0 - p0.0);
                let h2 = (p2.1 - p1.1).atan2(p2.0 - p1.0);
                let d = (h2 - h1 + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
                    - std::f64::consts::PI;
                d / (0.5 * (line.dl[i - 1] + line.dl[i])).max(0.5)
            };
            line.kappa.push(k);
        }
        lines.push(line);
    }
    lines
}

/// Whether heights within `d` of `g` (pinned samples exactly at their pin) exist under `grade`; the index
/// where it first fails, if it does.
fn fails_at(g: &[f64], dl: &[f64], pin: &[Option<f64>], grade: f64, d: f64) -> Option<usize> {
    let iv = |i: usize| match pin[i] {
        Some(h) => (h, h),
        None => (g[i] - d, g[i] + d),
    };
    let (mut lo, mut hi) = iv(0);
    for i in 1..g.len() {
        let step = grade * dl[i - 1];
        lo -= step;
        hi += step;
        let (a, b) = iv(i);
        lo = lo.max(a);
        hi = hi.min(b);
        if lo > hi + 1e-9 {
            return Some(i);
        }
    }
    None
}

/// The smallest `d`, where it fails first (just below it), and whether pins at the far end had to be dropped
/// because the pins cannot be joined at this grade at all.
fn min_d(g: &[f64], dl: &[f64], pin: &[Option<f64>], grade: f64) -> (f64, Option<usize>, bool) {
    let mut pins = pin.to_vec();
    let mut relaxed = false;
    if fails_at(g, dl, &pins, grade, 400.0).is_some() {
        relaxed = true;
        let half = g.len() / 2;
        for p in pins.iter_mut().skip(half) {
            *p = None;
        }
        if fails_at(g, dl, &pins, grade, 400.0).is_some() {
            pins = vec![None; g.len()];
        }
    }
    let (mut lo, mut hi) = (0.0_f64, 400.0_f64);
    if fails_at(g, dl, &pins, grade, 0.0).is_none() {
        return (0.0, None, relaxed);
    }
    for _ in 0..34 {
        let mid = 0.5 * (lo + hi);
        if fails_at(g, dl, &pins, grade, mid).is_some() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (hi, fails_at(g, dl, &pins, grade, lo), relaxed)
}

fn grounds(line: &Line, base: &Heightmap, off: &[f64]) -> Vec<f64> {
    (0..line.n())
        .map(|i| line.ground(base, i, off[i]))
        .collect()
}

/// Shifted-line segment lengths.
fn shifted_dl(line: &Line, off: &[f64]) -> Vec<f64> {
    (1..line.n())
        .map(|i| {
            let (a, b) = (line.shifted(i - 1, off[i - 1]), line.shifted(i, off[i]));
            (b.0 - a.0).hypot(b.1 - a.1).max(0.5)
        })
        .collect()
}

fn d_of(line: &Line, base: &Heightmap, off: &[f64], grade: f64) -> (f64, Option<usize>, bool) {
    let g = grounds(line, base, off);
    let dl = shifted_dl(line, off);
    min_d(&g, &dl, &line.pin, grade)
}

/// The same with the pins ignored: what the ground alone along the line allows.
fn d_free(line: &Line, base: &Heightmap, off: &[f64], grade: f64) -> (f64, Option<usize>, bool) {
    let g = grounds(line, base, off);
    let dl = shifted_dl(line, off);
    min_d(&g, &dl, &vec![None; g.len()], grade)
}

/// Km of the line where the ground itself along the line is steeper than `grade` over 12.5 m.
fn steep_km(line: &Line, base: &Heightmap, grade: f64) -> f64 {
    let step = 2.5;
    let n = (line.len / step).floor() as usize;
    let mut g = Vec::new();
    let mut br = Vec::new();
    for k in 0..=n {
        let sta = k as f64 * step;
        let (p, seg) = line.at_station(sta);
        g.push(f64::from(base.sample(p.0, p.1).height));
        br.push(line.jbridge[seg]);
    }
    let mut m = 0.0;
    for k in 0..g.len().saturating_sub(5) {
        if br[k..=k + 5].iter().any(|b| *b) {
            continue;
        }
        if (g[k + 5] - g[k]).abs() / 12.5 > grade {
            m += step;
        }
    }
    m
}

// ---- the clash index: every strip as segments with planned heights

struct Sg {
    strip: usize,
    a: (f64, f64, f64),
    b: (f64, f64, f64),
    sa: f64,
    sb: f64,
}

struct Ctx {
    segs: Vec<Sg>,
    grid: HashMap<(i32, i32), Vec<u32>>,
}

const GRID_M: f64 = 25.0;
const CLASH_M: f64 = 20.0;
const CLASH_DH: f64 = 1.0;

fn planned_at(line: &Line, strips: &[DStrip], s: f64) -> f64 {
    let (_, seg) = line.at_station(s);
    let l = line.cs[seg + 1] - line.cs[seg];
    let t = if l > 0.0 { (s - line.cs[seg]) / l } else { 0.0 };
    let (a, b) = (
        strips[line.strip].joints[seg],
        strips[line.strip].joints[seg + 1],
    );
    a.2 + t.clamp(0.0, 1.0) * (b.2 - a.2)
}

/// Segments of everything: tracks from their samples (shifted by `off` when given), the rest from joints.
fn build_ctx(lines: &[Line], strips: &[DStrip], off: Option<&[Vec<f64>]>) -> Ctx {
    let mut segs = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        if line.track() {
            let zero;
            let o: &[f64] = if let Some(all) = off {
                &all[li]
            } else {
                zero = vec![0.0; line.n()];
                &zero
            };
            for i in 1..line.n() {
                let mid = 0.5 * (line.st[i - 1] + line.st[i]);
                let (_, seg) = line.at_station(mid);
                if line.jbridge[seg] {
                    continue;
                }
                let (pa, pb) = (line.shifted(i - 1, o[i - 1]), line.shifted(i, o[i]));
                segs.push(Sg {
                    strip: line.strip,
                    a: (pa.0, pa.1, planned_at(line, strips, line.st[i - 1])),
                    b: (pb.0, pb.1, planned_at(line, strips, line.st[i])),
                    sa: line.st[i - 1],
                    sb: line.st[i],
                });
            }
        } else {
            let s = &strips[line.strip];
            for i in 0..s.joints.len() - 1 {
                if s.bridge.get(i).copied().unwrap_or(false) {
                    continue;
                }
                segs.push(Sg {
                    strip: line.strip,
                    a: s.joints[i],
                    b: s.joints[i + 1],
                    sa: line.cs[i],
                    sb: line.cs[i + 1],
                });
            }
        }
    }
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (k, sg) in segs.iter().enumerate() {
        let cell = |v: f64| (v / GRID_M).floor() as i32;
        let (x0, x1) = (cell(sg.a.0.min(sg.b.0)), cell(sg.a.0.max(sg.b.0)));
        let (y0, y1) = (cell(sg.a.1.min(sg.b.1)), cell(sg.a.1.max(sg.b.1)));
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                grid.entry((cx, cy)).or_default().push(k as u32);
            }
        }
    }
    Ctx { segs, grid }
}

/// Whether a point of `line` (sample `i`, ground `g`) is within 20 m of another road whose planned height
/// differs from the ground there by more than 1 m. The road a chain end is pinned to, near that end, and
/// the chain's own legs within 60 m along the line, do not count.
fn clash_at(ctx: &Ctx, line: &Line, i: usize, p: (f64, f64), g: f64) -> bool {
    let (cx, cy) = ((p.0 / GRID_M).floor() as i32, (p.1 / GRID_M).floor() as i32);
    for dx in -1..=1 {
        for dy in -1..=1 {
            let Some(list) = ctx.grid.get(&(cx + dx, cy + dy)) else {
                continue;
            };
            for k in list {
                let sg = &ctx.segs[*k as usize];
                let (d, t) = seg_dist(p, (sg.a.0, sg.a.1), (sg.b.0, sg.b.1));
                if d > CLASH_M {
                    continue;
                }
                let s_there = sg.sa + t * (sg.sb - sg.sa);
                if sg.strip == line.strip && (s_there - line.st[i]).abs() < 60.0 {
                    continue;
                }
                if line.owner[0] == Some(sg.strip) && line.st[i] < 40.0 {
                    continue;
                }
                if line.owner[1] == Some(sg.strip) && line.len - line.st[i] < 40.0 {
                    continue;
                }
                let h = sg.a.2 + t * (sg.b.2 - sg.a.2);
                if (g - h).abs() > CLASH_DH {
                    return true;
                }
            }
        }
    }
    false
}

struct Cfg {
    grade: f64,
    reach: f64,
    slope: f64,
    lambda: f64,
    clash_pen: f64,
}

/// The offsets that minimise the grade excess over the ceiling (integrated over length), plus a small cost
/// per metre of offset, plus (when `ctx` is given) a cost per metre for being in a clash.
fn shift_dp(line: &Line, base: &Heightmap, map_m: f64, cfg: &Cfg, ctx: Option<&Ctx>) -> Vec<f64> {
    let n = line.n();
    let m = (cfg.reach / OFFSET_STEP_M).round() as i64;
    let k = (2 * m + 1) as usize;
    let off_of = |a: usize| (a as i64 - m) as f64 * OFFSET_STEP_M;
    let mut g = vec![0.0; n * k];
    let mut ok = vec![false; n * k];
    let mut un = vec![0.0; n * k];
    for i in 0..n {
        let lw = match (i.checked_sub(1).map(|j| line.dl[j]), line.dl.get(i)) {
            (Some(a), Some(b)) => 0.5 * (a + b),
            (Some(a), None) => a,
            (None, Some(b)) => *b,
            _ => 0.0,
        };
        let fixed = line.pin[i].is_some() || line.bground[i].is_some();
        for a in 0..k {
            let o = off_of(a);
            let idx = i * k + a;
            if fixed && a as i64 != m {
                continue;
            }
            let p = line.shifted(i, o);
            if p.0 < 0.0 || p.1 < 0.0 || p.0 > map_m || p.1 > map_m {
                continue;
            }
            // do not cut through the inside of a bend
            let kap = line.kappa[i];
            if kap.abs() > 1e-9 && o * kap.signum() > 0.85 / kap.abs() {
                continue;
            }
            ok[idx] = true;
            let gh = line.ground(base, i, o);
            g[idx] = line.pin[i].unwrap_or(gh);
            un[idx] = cfg.lambda * o.abs() * lw;
            if let (Some(ctx), true) = (ctx, cfg.clash_pen > 0.0)
                && !fixed
                && clash_at(ctx, line, i, p, gh)
            {
                un[idx] += cfg.clash_pen * lw;
            }
        }
    }
    let inf = f64::INFINITY;
    let mut cost = vec![inf; n * k];
    let mut from = vec![0_i8; n * k];
    for a in 0..k {
        if ok[a] {
            cost[a] = un[a];
        }
    }
    for i in 1..n {
        let dmax = ((cfg.slope * line.dl[i - 1] / OFFSET_STEP_M + 1e-9).floor() as i64).max(1);
        for b in 0..k {
            let bi = i * k + b;
            if !ok[bi] {
                continue;
            }
            let pb = line.shifted(i, off_of(b));
            let mut best = inf;
            let mut best_a = 0_i8;
            let lo = (b as i64 - dmax).max(0);
            let hi = (b as i64 + dmax).min(k as i64 - 1);
            for a in lo..=hi {
                let ai = (i - 1) * k + a as usize;
                if !ok[ai] || cost[ai] == inf {
                    continue;
                }
                let pa = line.shifted(i - 1, off_of(a as usize));
                let l = (pb.0 - pa.0).hypot(pb.1 - pa.1).max(0.5);
                let excess = (((g[bi] - g[ai]).abs() / l) - cfg.grade).max(0.0) * l;
                let c = cost[ai] + excess;
                if c < best {
                    best = c;
                    best_a = (a - b as i64) as i8;
                }
            }
            if best < inf {
                cost[bi] = best + un[bi];
                from[bi] = best_a;
            }
        }
    }
    let last = (n - 1) * k;
    let mut b = (0..k)
        .filter(|a| cost[last + a] < inf)
        .min_by(|x, y| cost[last + x].total_cmp(&cost[last + y]))
        .unwrap_or(m as usize);
    let mut off = vec![0.0; n];
    for i in (0..n).rev() {
        off[i] = off_of(b);
        if i > 0 {
            b = (b as i64 + i64::from(from[i * k + b])) as usize;
        }
    }
    off
}

fn quant(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    pct(v, q)
}

/// "chains/km | share of chains and of km at d <= 0.5, 2, 5 and > 10 | median, p90".
fn bucket_line(items: &[(f64, f64)]) -> String {
    let n = items.len();
    let km: f64 = items.iter().map(|x| x.0).sum::<f64>() / 1000.0;
    let share = |f: &dyn Fn(f64) -> bool| {
        let c = items.iter().filter(|x| f(x.1)).count() as f64 / n.max(1) as f64 * 100.0;
        let k = items.iter().filter(|x| f(x.1)).map(|x| x.0).sum::<f64>() / 1000.0 / km.max(1e-9)
            * 100.0;
        format!("{c:3.0}/{k:3.0}")
    };
    let mut d: Vec<f64> = items
        .iter()
        .map(|x| x.1)
        .filter(|x| x.is_finite())
        .collect();
    format!(
        "{n:4} ch {km:6.1} km | <=0.5 {} | <=2 {} | <=5 {} | >10 {} | p50 {:5.2} p90 {:6.2}",
        share(&|d| d <= 0.5),
        share(&|d| d <= 2.0),
        share(&|d| d <= 5.0),
        share(&|d| d > 10.0),
        quant(&mut d, 0.5),
        quant(&mut d, 0.9)
    )
}

const KLINGER: &str = "158289388:259090646-278531300";

fn shift_study(strips: &[DStrip], base: &Heightmap) {
    println!(
        "\n######## MODE 1: pins as the build has them (a pinned end is held at the other road's planned height)"
    );
    shift_mode(strips, base, false);
    println!(
        "\n######## MODE 2: pins ignored (what the ground alone along the line allows; the offset is still 0 at a pinned end)"
    );
    shift_mode(strips, base, true);
}

fn shift_mode(strips: &[DStrip], base: &Heightmap, free: bool) {
    let d_of = if free { d_free } else { d_of };
    let t0 = Instant::now();
    let map_m = f64::from(base.size - 1) * f64::from(base.cell_m);
    let lines = build_lines(strips, base);
    let zero: Vec<Vec<f64>> = lines.iter().map(|l| vec![0.0; l.n()]).collect();
    let tracks: Vec<usize> = (0..lines.len()).filter(|i| lines[*i].track()).collect();
    println!(
        "\n#### SHIFT STUDY: size {}, cell {} m, {} strips, {} lines, {} tracks ({:.1} km), sample {} m",
        base.size,
        base.cell_m,
        strips.len(),
        lines.len(),
        tracks.len(),
        tracks.iter().map(|i| lines[*i].len).sum::<f64>() / 1000.0,
        SAMPLE_STEP_M
    );
    let klinger: Option<usize> = tracks
        .iter()
        .copied()
        .find(|i| lines[*i].ids.iter().any(|id| id == KLINGER));
    println!(
        "Klingerweg strip: {:?}",
        klinger.map(|i| (
            lines[i].strip,
            lines[i].len,
            lines[i].pin.iter().filter(|p| p.is_some()).count()
        ))
    );
    let pinned_ends = tracks
        .iter()
        .map(|i| lines[*i].owner.iter().filter(|o| o.is_some()).count())
        .sum::<usize>();
    println!(
        "track ends pinned to another road: {pinned_ends} of {} ({} free)",
        tracks.len() * 2,
        tracks.len() * 2 - pinned_ends
    );

    if !free {
        println!(
            "\n#### pinned track ends: how far is the other road's planned height from the ground there?"
        );
        let mut by_owner: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for &i in &tracks {
            let l = &lines[i];
            for (end, k) in [(0, 0), (1, l.n() - 1)] {
                if let (Some(ow), Some(h)) = (l.owner[end], l.pin[k]) {
                    let g = f64::from(base.sample(l.pts[k].0, l.pts[k].1).height);
                    by_owner
                        .entry(format!("{:?}", strips[ow].fam))
                        .or_default()
                        .push((h - g).abs());
                }
            }
        }
        for (fam, mut v) in by_owner {
            let n = v.len();
            let over = |t: f64| v.iter().filter(|x| **x > t).count();
            println!(
                "  pinned to {fam:5} {n:4} ends | |planned - ground| > 1 m: {}, > 2 m: {}, > 5 m: {}, > 10 m: {} | p50 {:.2} p90 {:.2} m",
                over(1.0),
                over(2.0),
                over(5.0),
                over(10.0),
                quant(&mut v, 0.5),
                quant(&mut v, 0.9)
            );
        }
    }
    // ---- A
    println!(
        "\n#### A. smallest d (m) for a profile within d of the ground, at the grade ceiling G"
    );
    println!(
        "columns: chains, km | share of chains/share of km with d <= 0.5, <= 2, <= 5 and > 10 m | median and p90 of d"
    );
    let ceilings: [f64; 6] = [0.18, 0.25, 0.30, 0.36, 0.45, 0.60];
    let groups = ["Grav", "Mud drivable", "Mud not drivable"];
    let mut d0: BTreeMap<(usize, u32), (f64, Option<usize>, bool)> = BTreeMap::new();
    for g in ceilings {
        let key = (g * 100.0).round() as u32;
        for (li, line) in lines.iter().enumerate() {
            if line.track() {
                d0.insert((li, key), d_of(line, base, &zero[li], g));
            }
        }
    }
    for g in ceilings {
        let key = (g * 100.0).round() as u32;
        for grp in groups {
            let sel: Vec<usize> = tracks
                .iter()
                .copied()
                .filter(|i| lines[*i].group() == grp)
                .collect();
            let items: Vec<(f64, f64)> = sel
                .iter()
                .map(|i| (lines[*i].len, d0[&(*i, key)].0))
                .collect();
            let steep: f64 = sel
                .iter()
                .map(|i| steep_km(&lines[*i], base, g))
                .sum::<f64>()
                / 1000.0;
            let relaxed = sel.iter().filter(|i| d0[&(**i, key)].2).count();
            println!(
                "A G={:2.0}% {grp:17} {} | ground steeper than G over 12.5 m: {steep:5.2} km | pins not joinable: {relaxed}",
                g * 100.0,
                bucket_line(&items)
            );
        }
    }
    println!("public roads at their own ceiling (for scale):");
    for fam in [Family::Asf1, Family::Asf2, Family::Asf3, Family::City] {
        let g = naves_core::limits::grade_ceiling(fam);
        let sel: Vec<&Line> = lines.iter().filter(|l| l.fam == fam).collect();
        let items: Vec<(f64, f64)> = sel
            .iter()
            .map(|l| (l.len, d_of(l, base, &vec![0.0; l.n()], g).0))
            .collect();
        let steep: f64 = sel.iter().map(|l| steep_km(l, base, g)).sum::<f64>() / 1000.0;
        println!(
            "A public {fam:?} G={:4.1}% {} | ground steeper: {steep:5.2} km",
            g * 100.0,
            bucket_line(&items)
        );
    }
    println!("track families at their own ceilings (Grav 27 %, Mud 25.2 %), today's rule:");
    for (grp, g) in [
        ("Grav", 0.27),
        ("Mud drivable", 0.252),
        ("Mud not drivable", 0.252),
    ] {
        let items: Vec<(f64, f64)> = tracks
            .iter()
            .filter(|i| lines[**i].group() == grp)
            .map(|i| (lines[*i].len, d_of(&lines[*i], base, &zero[*i], g).0))
            .collect();
        println!(
            "A today {grp:17} G={:4.1}% {}",
            g * 100.0,
            bucket_line(&items)
        );
    }
    let worst_table = |key: u32, g: f64, extra: &dyn Fn(usize) -> String| {
        let mut order: Vec<usize> = tracks.clone();
        order.sort_by(|a, b| d0[&(*b, key)].0.total_cmp(&d0[&(*a, key)].0));
        for i in order.iter().take(20) {
            let l = &lines[*i];
            let (d, at, _) = d0[&(*i, key)];
            let g0 = grounds(l, base, &zero[*i]);
            let mean = (g0[g0.len() - 1] - g0[0]).abs() / l.len * 100.0;
            let spot = at.map_or("-".to_string(), |k| {
                format!("({:.0},{:.0})", l.pts[k].0, l.pts[k].1)
            });
            println!(
                "  strip {:4} {:5} {:16} {:6.0} m  mean grade {:4.1} %  d {:6.2} m at {spot}{}  [{}]",
                l.strip,
                format!("{:?}", l.fam),
                l.group(),
                l.len,
                mean,
                d,
                extra(*i),
                l.ids[0]
            );
        }
        let _ = g;
    };
    for g in [0.25_f64, 0.36] {
        let key = (g * 100.0).round() as u32;
        println!("twenty worst track chains at G = {:.0} %:", g * 100.0);
        worst_table(key, g, &|_| String::new());
    }
    if let Some(i) = klinger {
        let l = &lines[i];
        print!(
            "Klingerweg (strip {}, {:.0} m, {}): d at G =",
            l.strip,
            l.len,
            l.group()
        );
        for g in ceilings {
            let key = (g * 100.0).round() as u32;
            let (d, at, relaxed) = d0[&(i, key)];
            print!(
                " {:.0}%: {d:.2} m{}{}",
                g * 100.0,
                at.map_or(String::new(), |k| format!(
                    " at ({:.0},{:.0})",
                    l.pts[k].0, l.pts[k].1
                )),
                if relaxed { " (pins relaxed)" } else { "" }
            );
        }
        println!();
        let g0 = grounds(l, base, &zero[i]);
        println!(
            "  ends: ground {:.1} m -> {:.1} m, pins {:?} / {:?}",
            g0[0],
            g0[g0.len() - 1],
            l.pin[0],
            l.pin[l.n() - 1]
        );
    }
    println!("A done {:.1} s", t0.elapsed().as_secs_f64());

    // ---- B
    println!(
        "\n#### B. what a sideways shift buys (offset step {OFFSET_STEP_M} m, cost 0.001 m per m of offset and length)"
    );
    struct Run {
        g: f64,
        r: f64,
        slope: f64,
        pen: bool,
        off: Vec<Vec<f64>>,
        d: BTreeMap<usize, (f64, Option<usize>, bool)>,
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut configs: Vec<(f64, f64, f64, bool)> = Vec::new();
    for g in [0.25_f64, 0.36] {
        for r in [5.0, 10.0, 15.0] {
            configs.push((g, r, 0.25, false));
        }
        configs.push((g, 10.0, 0.5, false));
    }
    // the clash variant (C): after the plain runs, which it needs the clash index of
    let ctx0 = build_ctx(&lines, strips, None);
    configs.push((0.36, 10.0, 0.25, true));
    for (g, r, slope, pen) in configs {
        let cfg = Cfg {
            grade: g,
            reach: r,
            slope,
            lambda: 0.001,
            clash_pen: if pen { 0.25 } else { 0.0 },
        };
        let mut off = vec![Vec::new(); lines.len()];
        let mut d = BTreeMap::new();
        for &i in &tracks {
            let o = shift_dp(
                &lines[i],
                base,
                map_m,
                &cfg,
                if pen { Some(&ctx0) } else { None },
            );
            d.insert(i, d_of(&lines[i], base, &o, g));
            off[i] = o;
        }
        runs.push(Run {
            g,
            r,
            slope,
            pen,
            off,
            d,
        });
        eprintln!(
            "run G {g} R {r} slope {slope} pen {pen} done {:.1} s",
            t0.elapsed().as_secs_f64()
        );
    }
    for run in runs.iter().filter(|r| !r.pen) {
        let key = (run.g * 100.0).round() as u32;
        println!(
            "\nB G={:.0}% R={:.0} m slope {} m/m",
            run.g * 100.0,
            run.r,
            run.slope
        );
        for grp in groups {
            let sel: Vec<usize> = tracks
                .iter()
                .copied()
                .filter(|i| lines[*i].group() == grp)
                .collect();
            let before: Vec<(f64, f64)> = sel
                .iter()
                .map(|i| (lines[*i].len, d0[&(*i, key)].0))
                .collect();
            let after: Vec<(f64, f64)> = sel.iter().map(|i| (lines[*i].len, run.d[i].0)).collect();
            let mut imp: Vec<f64> = sel
                .iter()
                .filter(|i| d0[&(**i, key)].0.is_finite() && run.d[i].0.is_finite())
                .map(|i| d0[&(*i, key)].0 - run.d[i].0)
                .collect();
            let n1 = imp.iter().filter(|x| **x > 1.0).count();
            let n5 = imp.iter().filter(|x| **x > 5.0).count();
            let mut abs_o: Vec<f64> = sel
                .iter()
                .flat_map(|i| run.off[*i].iter().map(|o| o.abs()))
                .collect();
            let half = abs_o.iter().filter(|o| **o > run.r / 2.0 + 1e-9).count() as f64
                / abs_o.len().max(1) as f64
                * 100.0;
            let l0: f64 = sel.iter().map(|i| lines[*i].len).sum();
            let l1: f64 = sel
                .iter()
                .map(|i| lines[*i].length_with(&run.off[*i]))
                .sum();
            println!("  {grp:17} before {}", bucket_line(&before));
            println!("  {:17} after  {}", "", bucket_line(&after));
            println!(
                "  {:17} improvement p50 {:5.2} p90 {:6.2} m; >1 m: {n1}, >5 m: {n5} | |offset| p50 {:4.2} p90 {:5.2} m, share > R/2: {half:4.1} % | length {:+.2} %",
                "",
                quant(&mut imp, 0.5),
                quant(&mut imp, 0.9),
                quant(&mut abs_o, 0.5),
                quant(&mut abs_o, 0.9),
                (l1 / l0 - 1.0) * 100.0
            );
        }
    }
    if let Some(i) = klinger {
        println!("\nKlingerweg after the shift:");
        println!(
            "  d unshifted: G25 {:.2}, G36 {:.2}",
            d0[&(i, 25)].0,
            d0[&(i, 36)].0
        );
        for run in runs.iter().filter(|r| !r.pen) {
            let o = &run.off[i];
            let l1 = lines[i].length_with(o);
            let mx = o.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
            println!(
                "  G={:.0}% R={:2.0} slope {}: d {:.2} m, max |offset| {mx:.2} m, length {:.0} -> {l1:.0} m",
                run.g * 100.0,
                run.r,
                run.slope,
                run.d[&i].0,
                lines[i].len
            );
        }
    }
    for g in [0.25_f64, 0.36] {
        let key = (g * 100.0).round() as u32;
        println!(
            "\ntwenty worst chains of A at G = {:.0} %, after the shift (d unshifted | R=5 | 10 | 15):",
            g * 100.0
        );
        let cols: Vec<&Run> = [5.0, 10.0, 15.0]
            .iter()
            .filter_map(|r| {
                runs.iter()
                    .find(|x| !x.pen && x.slope == 0.25 && x.g == g && x.r == *r)
            })
            .collect();
        worst_table(key, g, &|i| {
            let mut s = String::from("  shifted:");
            for c in &cols {
                let _ = write!(s, " {:.2}", c.d[&i].0);
            }
            s
        });
    }

    // ---- C
    println!(
        "\n#### C. clashes: track samples within {CLASH_M} m of another road (centre to centre) whose planned height differs from the ground by more than {CLASH_DH} m"
    );
    println!(
        "(counted per 5 m sample; the road a chain end is pinned to, near that end, and the chain's own legs within 60 m along the line do not count; other tracks: shifted too when shifted)"
    );
    let count_clash = |off: Option<&[Vec<f64>]>| -> BTreeMap<String, (usize, f64)> {
        let ctx = build_ctx(&lines, strips, off);
        let mut out: BTreeMap<String, (usize, f64)> = BTreeMap::new();
        for &i in &tracks {
            let l = &lines[i];
            let o: Vec<f64> = off.map_or_else(|| vec![0.0; l.n()], |a| a[i].clone());
            for k in 0..l.n() {
                if l.pin[k].is_some() || l.bground[k].is_some() {
                    continue;
                }
                let p = l.shifted(k, o[k]);
                let g = l.ground(base, k, o[k]);
                if clash_at(&ctx, l, k, p, g) {
                    let w = match (k.checked_sub(1).map(|j| l.dl[j]), l.dl.get(k)) {
                        (Some(a), Some(b)) => 0.5 * (a + b),
                        (Some(a), None) => a,
                        (None, Some(b)) => *b,
                        _ => 0.0,
                    };
                    let e = out.entry(l.group()).or_default();
                    e.0 += 1;
                    e.1 += w;
                }
            }
        }
        out
    };
    let show = |label: &str, m: &BTreeMap<String, (usize, f64)>| {
        let n: usize = m.values().map(|x| x.0).sum();
        let km: f64 = m.values().map(|x| x.1).sum::<f64>() / 1000.0;
        let parts: Vec<String> = groups
            .iter()
            .map(|g| {
                let v = m.get(*g).copied().unwrap_or((0, 0.0));
                format!("{g} {} / {:.2} km", v.0, v.1 / 1000.0)
            })
            .collect();
        println!(
            "C {label:34} {n:5} samples {km:6.2} km | {}",
            parts.join(" | ")
        );
    };
    if !free {
        let c0 = count_clash(None);
        show("OSM line (before)", &c0);
        for run in &runs {
            let label = format!(
                "G={:.0}% R={:.0} slope {}{}",
                run.g * 100.0,
                run.r,
                run.slope,
                if run.pen { " + clash cost" } else { "" }
            );
            let c = count_clash(Some(&run.off));
            show(&label, &c);
        }
    }
    println!(
        "clash variant (R=10, G=36 %, 0.25 m cost per m for a clashing sample, others unshifted while choosing):"
    );
    let key = 36;
    let plain = runs
        .iter()
        .find(|r| !r.pen && r.g == 0.36 && r.r == 10.0 && r.slope == 0.25)
        .unwrap();
    let pen = runs.iter().find(|r| r.pen).unwrap();
    for grp in groups {
        let sel: Vec<usize> = tracks
            .iter()
            .copied()
            .filter(|i| lines[*i].group() == grp)
            .collect();
        let b: Vec<(f64, f64)> = sel
            .iter()
            .map(|i| (lines[*i].len, d0[&(*i, key)].0))
            .collect();
        let p: Vec<(f64, f64)> = sel.iter().map(|i| (lines[*i].len, plain.d[i].0)).collect();
        let v: Vec<(f64, f64)> = sel.iter().map(|i| (lines[*i].len, pen.d[i].0)).collect();
        println!("  {grp:17} before {}", bucket_line(&b));
        println!("  {:17} plain  {}", "", bucket_line(&p));
        println!("  {:17} clash  {}", "", bucket_line(&v));
        let mut abs_o: Vec<f64> = sel
            .iter()
            .flat_map(|i| pen.off[*i].iter().map(|o| o.abs()))
            .collect();
        println!(
            "  {:17} clash variant |offset| p50 {:.2} p90 {:.2}",
            "",
            quant(&mut abs_o, 0.5),
            quant(&mut abs_o, 0.9)
        );
    }

    if free {
        return;
    }
    // ---- D
    println!("\n#### D. three chains by hand (R=10 m, G=36 %, slope 0.25)");
    let mut picks: Vec<usize> = Vec::new();
    if let Some(i) = klinger {
        picks.push(i);
    }
    let mut cand: Vec<usize> = tracks
        .iter()
        .copied()
        .filter(|i| Some(*i) != klinger && lines[*i].len >= 100.0 && lines[*i].len <= 600.0)
        .collect();
    // the two chains that gain most in ground-only d
    let gain = |i: usize| {
        d_free(&lines[i], base, &zero[i], 0.36).0 - d_free(&lines[i], base, &plain.off[i], 0.36).0
    };
    cand.sort_by(|a, b| gain(*b).total_cmp(&gain(*a)));
    picks.extend(cand.iter().take(2));
    for i in picks {
        let l = &lines[i];
        let o = &plain.off[i];
        println!(
            "\nchain strip {} {:?} {} {:.0} m [{}]: d with pins {:.2} -> {:.2} m, ground-only d {:.2} -> {:.2} m, length {:.0} -> {:.0} m, pins {:?}/{:?}",
            l.strip,
            l.fam,
            l.group(),
            l.len,
            l.ids[0],
            d0[&(i, 36)].0,
            plain.d[&i].0,
            d_free(l, base, &zero[i], 0.36).0,
            d_free(l, base, o, 0.36).0,
            l.len,
            l.length_with(o),
            l.pin[0],
            l.pin[l.n() - 1]
        );
        println!(
            "  station | OSM ground | shifted ground | offset | side slope % (across, + = ground rises to the left) | shifted point"
        );
        let every = if l.n() > 60 { 4 } else { 2 };
        for k in (0..l.n()).step_by(every).chain(std::iter::once(l.n() - 1)) {
            let p = l.pts[k];
            let q = l.shifted(k, o[k]);
            let nn = l.nrm[k];
            let a = base.sample(p.0 + 3.0 * nn.0, p.1 + 3.0 * nn.1).height;
            let b = base.sample(p.0 - 3.0 * nn.0, p.1 - 3.0 * nn.1).height;
            println!(
                "  {:6.0} | {:7.1} | {:7.1} | {:6.2} | {:6.1} | ({:.0},{:.0})",
                l.st[k],
                l.ground(base, k, 0.0),
                l.ground(base, k, o[k]),
                o[k],
                f64::from(a - b) / 6.0 * 100.0,
                q.0,
                q.1
            );
        }
        let rough = (1..l.n())
            .map(|k| (o[k] - o[k - 1]).abs())
            .fold(0.0, f64::max);
        println!("  largest offset change between samples {rough:.2} m");
    }
    println!(
        "\n#### shift study done {:.1} s",
        t0.elapsed().as_secs_f64()
    );
}

// ======================================================================================================
// #### Junction study (2026-11-12): can every junction get one height from the ground?
//
// Throwaway measurement. Needs the strips dump and the graph dump written beside it (`<dump>.graph`, written by
// `SHIFT_DUMP`). Run `SHIFT_LOAD=<dump> JUNCTION_STUDY=1 [JUNCTION_ONLY=1]` (JUNCTION_ONLY skips the shift study).
// Junction = a graph crossing with three or more live arms, or a strip end lying on another road without a
// crossing there. See the report of the measurement for what is simplified.
// ======================================================================================================

const JN_RADII: [f64; 3] = [6.0, 10.0, 15.0];
const JN_MAIN: usize = 1;
const JN_GRID_M: f64 = 1.0;
const JN_ARM_REACH_M: f64 = 13.0;
const JN_ROUNDS: usize = 50;
const JN_MARGIN_M: f64 = 0.001;
const JN_TOL_M: f64 = 0.01;
/// Ratio of the mobility of two junctions whose most important roads differ by one rank.
const JN_RANK_RATIO: f64 = 2.0;

#[derive(Clone, Copy)]
struct Ceils {
    asf: f64,
    grav: f64,
    mud: f64,
}
const CEIL_PROPOSED: Ceils = Ceils {
    asf: 0.27,
    grav: 0.36,
    mud: 0.45,
};
const CEIL_TODAY: Ceils = Ceils {
    asf: 0.27,
    grav: 0.27,
    mud: 0.252,
};
fn ceil_of(f: Family, c: &Ceils) -> f64 {
    match f {
        Family::Grav => c.grav,
        Family::Mud => c.mud,
        _ => c.asf,
    }
}
fn fam_rank(f: Family) -> usize {
    match f {
        Family::Asf1 => 0,
        Family::Asf2 => 1,
        Family::Asf3 => 2,
        Family::City => 3,
        Family::Grav => 4,
        Family::Mud => 5,
        Family::Rail => 6,
        Family::RailSmall => 7,
        // a water piece is no line of the analysis' graph
        Family::Water => 8,
    }
}

struct GraphDump {
    cross: Vec<((f64, f64), Vec<String>)>,
    joins: Vec<(f64, f64)>,
}

fn load_graph(path: &str) -> Option<GraphDump> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut g = GraphDump {
        cross: Vec::new(),
        joins: Vec::new(),
    };
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] == "C" {
            let arms = f[4]
                .split(',')
                .filter(|a| !a.is_empty())
                .map(|a| a.split('@').next().unwrap().to_string())
                .collect();
            g.cross
                .push(((f[2].parse().unwrap(), f[3].parse().unwrap()), arms));
        } else if f[0] == "P" {
            g.joins.push((f[1].parse().unwrap(), f[2].parse().unwrap()));
        }
    }
    Some(g)
}

#[derive(Clone)]
struct JArm {
    line: usize,
    station: f64,
    end: Option<usize>,
    half: f64,
}

struct Junc {
    pt: (f64, f64),
    kind: &'static str,
    graph_arms: usize,
    arms: Vec<JArm>,
    med: [f64; 3],
    mean: [f64; 3],
    spread: [f64; 3],
    point_h: f64,
    rank: usize,
}

/// Nearest point of a line to `p`: distance and station.
fn jn_project(line: &Line, p: (f64, f64)) -> (f64, f64) {
    let mut best = (f64::INFINITY, 0.0);
    for k in 0..line.jp.len() - 1 {
        let (d, t) = seg_dist(p, line.jp[k], line.jp[k + 1]);
        if d < best.0 {
            best = (d, line.cs[k] + t * (line.cs[k + 1] - line.cs[k]));
        }
    }
    best
}

/// Half the length of the junction piece of a strip that carries a station, or 0.
fn jn_half(strip: &DStrip, line: &Line, station: f64) -> f64 {
    for k in 0..line.jp.len() - 1 {
        if strip.junction.get(k).copied().unwrap_or(false) {
            let mid = 0.5 * (line.cs[k] + line.cs[k + 1]);
            if (mid - station).abs() < 4.0 {
                return 0.5 * (line.cs[k + 1] - line.cs[k]);
            }
        }
    }
    0.0
}

fn jn_end(line: &Line, station: f64) -> Option<usize> {
    if station <= 3.0 {
        Some(0)
    } else if station >= line.len - 3.0 {
        Some(1)
    } else {
        None
    }
}

/// Planned height of a strip at a station.
fn jn_z(strip: &DStrip, line: &Line, s: f64) -> f64 {
    let nseg = line.jp.len() - 1;
    let seg = (line.cs.partition_point(|c| *c <= s).saturating_sub(1)).min(nseg - 1);
    let l = line.cs[seg + 1] - line.cs[seg];
    let t = if l > 0.0 {
        ((s - line.cs[seg]) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    strip.joints[seg].2 + t * (strip.joints[seg + 1].2 - strip.joints[seg].2)
}

fn jn_med(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn jn_ground(base: &Heightmap, pt: (f64, f64)) -> ([f64; 3], [f64; 3], [f64; 3], f64) {
    let rmax = JN_RADII[2];
    let mut pts: Vec<(f64, f64)> = Vec::new();
    let n = (rmax / JN_GRID_M) as i32;
    for i in -n..=n {
        for j in -n..=n {
            let (dx, dy) = (f64::from(i) * JN_GRID_M, f64::from(j) * JN_GRID_M);
            pts.push((
                dx.hypot(dy),
                f64::from(base.sample(pt.0 + dx, pt.1 + dy).height),
            ));
        }
    }
    let (mut med, mut mean, mut spread) = ([0.0; 3], [0.0; 3], [0.0; 3]);
    for (k, r) in JN_RADII.iter().enumerate() {
        let mut v: Vec<f64> = pts.iter().filter(|p| p.0 <= *r).map(|p| p.1).collect();
        mean[k] = v.iter().sum::<f64>() / v.len() as f64;
        let (lo, hi) = v
            .iter()
            .fold((f64::MAX, f64::MIN), |a, x| (a.0.min(*x), a.1.max(*x)));
        spread[k] = hi - lo;
        med[k] = jn_med(&mut v);
    }
    (med, mean, spread, f64::from(base.sample(pt.0, pt.1).height))
}

struct Link {
    line: usize,
    a: Option<usize>,
    b: Option<usize>,
    from: f64,
    to: f64,
    ds: f64,
    len: f64,
    fam: Family,
    group: String,
    g: Vec<f64>,
    zp: Vec<f64>,
    br: Vec<bool>,
}

impl Link {
    fn dl(&self) -> f64 {
        self.len / (self.g.len() - 1) as f64
    }
    fn jj(&self) -> bool {
        self.a.is_some() && self.b.is_some()
    }
}

fn jn_build(
    strips: &[DStrip],
    lines: &[Line],
    graph: &GraphDump,
    base: &Heightmap,
) -> (Vec<Junc>, Vec<Link>) {
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    for (li, l) in lines.iter().enumerate() {
        for id in &l.ids {
            for part in id.split('|') {
                let e = by_id.entry(part.to_string()).or_default();
                if !e.contains(&li) {
                    e.push(li);
                }
            }
        }
    }
    let strip_line: HashMap<usize, usize> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| (l.strip, i))
        .collect();
    let mut juncs: Vec<Junc> = Vec::new();
    let mut claimed: BTreeSet<(usize, usize)> = BTreeSet::new();
    let (mut dangling, mut few_arms) = (0, 0);
    for (pt, arms) in &graph.cross {
        if arms.len() < 3 {
            continue;
        }
        let mut cand: BTreeSet<usize> = BTreeSet::new();
        for a in arms {
            if let Some(v) = by_id.get(a) {
                cand.extend(v.iter().copied());
            }
        }
        let mut ja: Vec<JArm> = Vec::new();
        for li in cand {
            let (d, s) = jn_project(&lines[li], *pt);
            if d <= JN_ARM_REACH_M {
                let half = jn_half(&strips[lines[li].strip], &lines[li], s);
                let end = jn_end(&lines[li], s);
                ja.push(JArm {
                    line: li,
                    station: match end {
                        Some(0) => 0.0,
                        Some(_) => lines[li].len,
                        None => s,
                    },
                    end,
                    half: if end.is_some() { 0.0 } else { half },
                });
            }
        }
        if ja.is_empty() {
            dangling += 1;
            continue;
        }
        let distinct: BTreeSet<usize> = ja.iter().map(|a| a.line).collect();
        if distinct.len() < 2 {
            few_arms += 1;
            continue;
        }
        let kind = if ja.iter().any(|a| a.half > 0.0) {
            "piece"
        } else if graph
            .joins
            .iter()
            .any(|p| (p.0 - pt.0).hypot(p.1 - pt.1) < 1.5)
        {
            "join"
        } else {
            "other"
        };
        for a in &ja {
            if let Some(e) = a.end {
                claimed.insert((a.line, e));
            }
        }
        juncs.push(Junc {
            pt: *pt,
            kind,
            graph_arms: arms.len(),
            arms: ja,
            med: [0.0; 3],
            mean: [0.0; 3],
            spread: [0.0; 3],
            point_h: 0.0,
            rank: 0,
        });
    }
    let n_graph = juncs.len();
    println!(
        "graph crossings with 3+ arms: {} ; kept as junctions {} ; no strip within {} m {} ; dropped because fewer than 2 strips meet there {}",
        graph.cross.iter().filter(|c| c.1.len() >= 3).count(),
        n_graph,
        JN_ARM_REACH_M,
        dangling,
        few_arms
    );
    // strip ends lying on another road without a crossing
    let mut near_graph = 0;
    let mut owner_missing = 0;
    for li in 0..lines.len() {
        for e in 0..2 {
            if claimed.contains(&(li, e)) {
                continue;
            }
            let l = &lines[li];
            let p = if e == 0 {
                l.jp[0]
            } else {
                l.jp[l.jp.len() - 1]
            };
            let Some((owner, _, _)) = meeting_d(strips, l.strip, p) else {
                continue;
            };
            let Some(&ol) = strip_line.get(&owner) else {
                owner_missing += 1;
                continue;
            };
            if let Some(bi) = juncs[..n_graph]
                .iter()
                .enumerate()
                .map(|(i, j)| (i, (j.pt.0 - p.0).hypot(j.pt.1 - p.1)))
                .filter(|x| x.1 < 12.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|x| x.0)
            {
                near_graph += 1;
                juncs[bi].arms.push(JArm {
                    line: li,
                    station: if e == 0 { 0.0 } else { l.len },
                    end: Some(e),
                    half: 0.0,
                });
                continue;
            }
            let (_, os) = jn_project(&lines[ol], p);
            let my = JArm {
                line: li,
                station: if e == 0 { 0.0 } else { l.len },
                end: Some(e),
                half: 0.0,
            };
            let existing = juncs
                .iter()
                .skip(n_graph)
                .position(|j| (j.pt.0 - p.0).hypot(j.pt.1 - p.1) < 6.0)
                .map(|i| i + n_graph);
            match existing {
                Some(ji) => {
                    juncs[ji].arms.push(my);
                    if !juncs[ji].arms.iter().any(|a| a.line == ol) {
                        juncs[ji].arms.push(JArm {
                            line: ol,
                            station: os,
                            end: jn_end(&lines[ol], os),
                            half: 0.0,
                        });
                    }
                }
                None => juncs.push(Junc {
                    pt: p,
                    kind: "end on road",
                    graph_arms: 0,
                    arms: vec![
                        my,
                        JArm {
                            line: ol,
                            station: os,
                            end: jn_end(&lines[ol], os),
                            half: 0.0,
                        },
                    ],
                    med: [0.0; 3],
                    mean: [0.0; 3],
                    spread: [0.0; 3],
                    point_h: 0.0,
                    rank: 0,
                }),
            }
        }
    }
    println!(
        "strip ends on another road without a crossing: junctions {} (ends attached to a crossing within 12 m that does not list them: {near_graph}; owner strip missing: {owner_missing})",
        juncs.len() - n_graph
    );
    {
        let at_arm: BTreeSet<(usize, usize)> = juncs
            .iter()
            .flat_map(|j| j.arms.iter().filter_map(|a| a.end.map(|e| (a.line, e))))
            .collect();
        let (mut pinned, mut covered) = (0, 0);
        for (li, l) in lines.iter().enumerate() {
            for e in 0..2 {
                let p = if e == 0 {
                    l.jp[0]
                } else {
                    l.jp[l.jp.len() - 1]
                };
                if meeting_d(strips, l.strip, p).is_some() {
                    pinned += 1;
                    if at_arm.contains(&(li, e)) {
                        covered += 1;
                    }
                }
            }
        }
        println!(
            "strip ends pinned to an earlier strip today: {pinned}; of these at a junction arm here: {covered}"
        );
    }
    for j in &mut juncs {
        let (m, me, sp, ph) = jn_ground(base, j.pt);
        j.med = m;
        j.mean = me;
        j.spread = sp;
        j.point_h = ph;
        j.rank = j
            .arms
            .iter()
            .map(|a| fam_rank(lines[a.line].fam))
            .min()
            .unwrap_or(5);
    }
    // links
    let mut per_line: Vec<Vec<(f64, Option<usize>, f64)>> = vec![Vec::new(); lines.len()];
    for (ji, j) in juncs.iter().enumerate() {
        for a in &j.arms {
            per_line[a.line].push((a.station, Some(ji), a.half));
        }
    }
    let mut links: Vec<Link> = Vec::new();
    let mut isolated = 0;
    for (li, entries) in per_line.iter_mut().enumerate() {
        let l = &lines[li];
        if entries.is_empty() {
            isolated += 1;
            continue;
        }
        entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut e: Vec<(f64, Option<usize>, f64)> = Vec::new();
        for x in entries.iter() {
            if e.last().is_some_and(|y| y.1 == x.1) {
                continue;
            }
            e.push(*x);
        }
        if e[0].0 > 0.5 {
            e.insert(0, (0.0, None, 0.0));
        }
        if e[e.len() - 1].0 < l.len - 0.5 {
            e.push((l.len, None, 0.0));
        }
        for w in e.windows(2) {
            let (a, b) = (w[0], w[1]);
            let from = a.0 + a.2;
            let to = b.0 - b.2;
            let len = (to - from).max(1.0);
            let n = ((len / SAMPLE_STEP_M).round() as usize).max(1);
            let mut g = Vec::new();
            let mut zp = Vec::new();
            let mut br = Vec::new();
            for k in 0..=n {
                let sta = (from + len * k as f64 / n as f64).clamp(0.0, l.len);
                let (p, seg) = l.at_station(sta);
                g.push(f64::from(base.sample(p.0, p.1).height));
                zp.push(jn_z(&strips[l.strip], l, sta));
                br.push(
                    k > 0
                        && k < n
                        && l.jbridge[seg]
                        && sta > l.cs[seg] + 0.01
                        && sta < l.cs[seg + 1] - 0.01,
                );
            }
            // ground under a deck: the line between the abutments
            let mut i = 0;
            while i <= n {
                if br[i] {
                    let s0 = i;
                    while i <= n && br[i] {
                        i += 1;
                    }
                    let (left, right) = (s0 - 1, i.min(n));
                    for k in s0..i {
                        let f = (k - left) as f64 / (right - left) as f64;
                        g[k] = g[left] + f * (g[right] - g[left]);
                    }
                } else {
                    i += 1;
                }
            }
            links.push(Link {
                line: li,
                a: a.1,
                b: b.1,
                from,
                to,
                ds: b.0 - a.0,
                len,
                fam: l.fam,
                group: l.group(),
                g,
                zp,
                br,
            });
        }
    }
    println!("strips without any junction: {isolated}");
    (juncs, links)
}

fn jn_d(l: &Link, grade: f64, pa: Option<f64>, pb: Option<f64>) -> Option<f64> {
    let n = l.g.len();
    let dl = vec![l.dl(); n - 1];
    let mut pin = vec![None; n];
    pin[0] = pa;
    pin[n - 1] = pb;
    if fails_at(&l.g, &dl, &pin, grade, 400.0).is_some() {
        return None;
    }
    if fails_at(&l.g, &dl, &pin, grade, 0.0).is_none() {
        return Some(0.0);
    }
    let (mut lo, mut hi) = (0.0_f64, 400.0_f64);
    for _ in 0..34 {
        let mid = 0.5 * (lo + hi);
        if fails_at(&l.g, &dl, &pin, grade, mid).is_some() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(hi)
}

fn jn_line(label: &str, mut v: Vec<f64>, thr: &[f64]) {
    let n = v.len();
    let over: Vec<String> = thr
        .iter()
        .map(|t| format!(">{t}: {}", v.iter().filter(|x| **x > *t).count()))
        .collect();
    println!(
        "  {label:42} n {n:5} p50 {:7.2} p90 {:7.2} max {:7.2} | {}",
        quant(&mut v, 0.5),
        quant(&mut v, 0.9),
        quant(&mut v, 1.0),
        over.join(", ")
    );
}

fn jn_group_rows(title: &str, items: &[(String, f64, f64)]) {
    // items: (group, len, d)
    println!("  {title}");
    let mut groups: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    for (g, l, d) in items {
        groups.entry(g.clone()).or_default().push((*l, *d));
    }
    for (g, v) in &groups {
        println!("    {g:17} {}", bucket_line(v).replace(" ch ", " lk "));
    }
    let all: Vec<(f64, f64)> = items.iter().map(|x| (x.1, x.2)).collect();
    println!(
        "    {:17} {}",
        "all",
        bucket_line(&all).replace(" ch ", " lk ")
    );
}

fn jn_over_stats(label: &str, links: &[&Link], h: &[f64], c: &Ceils) {
    // per group: n, km, over share, excess distribution
    let mut groups: BTreeMap<String, Vec<(f64, f64, f64, f64)>> = BTreeMap::new();
    for l in links {
        let (a, b) = (l.a.unwrap(), l.b.unwrap());
        let dh = (h[a] - h[b]).abs();
        let cl = ceil_of(l.fam, c);
        let need = dh / l.len;
        groups.entry(l.group.clone()).or_default().push((
            l.len,
            need,
            (dh - cl * l.len).max(0.0),
            (need - cl).max(0.0),
        ));
    }
    println!("  {label}");
    let all: Vec<(f64, f64, f64, f64)> = groups.values().flatten().copied().collect();
    let mut names: Vec<String> = groups.keys().cloned().collect();
    names.push("all".to_string());
    for g in &names {
        let v: &Vec<(f64, f64, f64, f64)> = if g == "all" { &all } else { &groups[g] };
        let n = v.len();
        let km: f64 = v.iter().map(|x| x.0).sum::<f64>() / 1000.0;
        let over: Vec<&(f64, f64, f64, f64)> = v.iter().filter(|x| x.2 > 1e-9).collect();
        let okm: f64 = 0.0 + over.iter().map(|x| x.0).sum::<f64>() / 1000.0;
        let mut ex: Vec<f64> = over.iter().map(|x| x.2).collect();
        let mut eg: Vec<f64> = over.iter().map(|x| x.3 * 100.0).collect();
        println!(
            "    {g:17} {n:5} lk {km:6.2} km | over {:4} lk ({:4.1} %) {okm:5.2} km ({:4.1} %) | move toward each other m: p50 {:5.2} p90 {:5.2} max {:6.2}; >1 m {}, >2 m {}, >5 m {} | excess grade pp: p50 {:5.1} p90 {:5.1} max {:6.1}",
            over.len(),
            over.len() as f64 / n.max(1) as f64 * 100.0,
            okm / km.max(1e-9) * 100.0,
            quant(&mut ex, 0.5),
            quant(&mut ex, 0.9),
            quant(&mut ex, 1.0),
            ex.iter().filter(|x| **x > 1.0).count(),
            ex.iter().filter(|x| **x > 2.0).count(),
            ex.iter().filter(|x| **x > 5.0).count(),
            quant(&mut eg, 0.5),
            quant(&mut eg, 0.9),
            quant(&mut eg, 1.0),
        );
    }
    // by length
    let buckets: [(&str, f64, f64); 4] = [
        ("< 15 m", 0.0, 15.0),
        ("15-30 m", 15.0, 30.0),
        ("30-60 m", 30.0, 60.0),
        (">= 60 m", 60.0, f64::MAX),
    ];
    for (name, lo, hi) in buckets {
        let in_b: Vec<&(f64, f64, f64, f64)> =
            all.iter().filter(|x| x.0 >= lo && x.0 < hi).collect();
        let over: Vec<&&(f64, f64, f64, f64)> = in_b.iter().filter(|x| x.2 > 1e-9).collect();
        let mut ex: Vec<f64> = over.iter().map(|x| x.2).collect();
        println!(
            "    length {name:8} links {:5} of which over {:4} ({:4.1} %) | move m p50 {:5.2} p90 {:5.2} max {:6.2}",
            in_b.len(),
            over.len(),
            over.len() as f64 / in_b.len().max(1) as f64 * 100.0,
            quant(&mut ex, 0.5),
            quant(&mut ex, 0.9),
            quant(&mut ex, 1.0)
        );
    }
}

fn jn_relax(h0: &[f64], cons: &[(usize, usize, f64)], mob: &[f64], rounds: usize) -> Vec<f64> {
    let mut h = h0.to_vec();
    for _ in 0..rounds {
        for &(a, b, cl) in cons {
            let dh = h[b] - h[a];
            let ex = dh.abs() - cl;
            if ex > 0.0 {
                let x = ex + JN_MARGIN_M;
                let sa = mob[a] / (mob[a] + mob[b]);
                let sgn = dh.signum();
                h[a] += sgn * x * sa;
                h[b] -= sgn * x * (1.0 - sa);
            }
        }
    }
    h
}

fn jn_over(h: &[f64], cons: &[(usize, usize, f64)]) -> Vec<usize> {
    cons.iter()
        .enumerate()
        .filter(|(_, c)| (h[c.1] - h[c.0]).abs() - c.2 > JN_TOL_M)
        .map(|(i, _)| i)
        .collect()
}

/// Smallest delta such that every junction of the component can lie within delta of its median and all
/// constraints hold; interval propagation, exact.
fn jn_minimax(nodes: &[usize], cons: &[(usize, usize, f64)], med: &[f64]) -> f64 {
    let feasible = |delta: f64| -> bool {
        let mut lo: HashMap<usize, f64> = nodes.iter().map(|n| (*n, med[*n] - delta)).collect();
        let mut hi: HashMap<usize, f64> = nodes.iter().map(|n| (*n, med[*n] + delta)).collect();
        for _ in 0..nodes.len() + 3 {
            let mut changed = false;
            for &(a, b, w) in cons {
                let (la, lb, ha, hb) = (lo[&a], lo[&b], hi[&a], hi[&b]);
                if la - w > lb {
                    lo.insert(b, la - w);
                    changed = true;
                }
                if lb - w > la {
                    lo.insert(a, lb - w);
                    changed = true;
                }
                if ha + w < hb {
                    hi.insert(b, ha + w);
                    changed = true;
                }
                if hb + w < ha {
                    hi.insert(a, hb + w);
                    changed = true;
                }
            }
            if nodes.iter().any(|n| lo[n] > hi[n] + 1e-9) {
                return false;
            }
            if !changed {
                return true;
            }
        }
        false
    };
    if feasible(0.0) {
        return 0.0;
    }
    let (mut lo, mut hi) = (0.0_f64, 200.0_f64);
    for _ in 0..30 {
        let mid = 0.5 * (lo + hi);
        if feasible(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

fn jn_components(nj: usize, cons: &[(usize, usize, f64)]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..nj).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut c = x;
        while p[c] != r {
            let nx = p[c];
            p[c] = r;
            c = nx;
        }
        r
    }
    for &(a, b, _) in cons {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut comp: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let used: BTreeSet<usize> = cons.iter().flat_map(|c| [c.0, c.1]).collect();
    for j in used {
        let r = find(&mut parent, j);
        comp.entry(r).or_default().push(j);
    }
    comp.into_values().collect()
}

fn junction_study(strips: &[DStrip], base: &Heightmap, graph: &GraphDump) {
    let t0 = Instant::now();
    let lines = build_lines(strips, base);
    println!(
        "\n#### junction study: size {}, cell {} m, {} strips, {} lines",
        base.size,
        base.cell_m,
        strips.len(),
        lines.len()
    );
    let (juncs, links) = jn_build(strips, &lines, graph, base);
    let nj = juncs.len();
    let fam_of = |a: &JArm| lines[a.line].fam;
    // ---------------- A
    println!("\n#### junction study A. the junctions");
    for kind in ["piece", "join", "other", "end on road"] {
        let v: Vec<&Junc> = juncs.iter().filter(|j| j.kind == kind).collect();
        println!("  kind {kind:12} {:5}", v.len());
    }
    println!("  total {nj}");
    let mut by_arms: BTreeMap<(String, usize), usize> = BTreeMap::new();
    for j in &juncs {
        let na = if j.graph_arms > 0 { j.graph_arms } else { 3 };
        *by_arms.entry((j.kind.to_string(), na.min(6))).or_default() += 1;
    }
    println!(
        "  by kind and number of arms (graph stretch ends, 'end on road' counted as 3; 6 = 6 or more): {by_arms:?}"
    );
    let mut combos: BTreeMap<String, usize> = BTreeMap::new();
    let mut most_important: BTreeMap<String, usize> = BTreeMap::new();
    for j in &juncs {
        let mut f: Vec<Family> = j.arms.iter().map(fam_of).collect();
        f.sort();
        f.dedup();
        *combos
            .entry(
                f.iter()
                    .map(|x| format!("{x:?}"))
                    .collect::<Vec<_>>()
                    .join("+"),
            )
            .or_default() += 1;
        *most_important.entry(format!("{:?}", f[0])).or_default() += 1;
    }
    let mut cv: Vec<(String, usize)> = combos.into_iter().collect();
    cv.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    println!("  families meeting (distinct families of the strips found at the junction), top 14:");
    for (k, v) in cv.iter().take(14) {
        println!("    {k:28} {v}");
    }
    println!("  by most important family at the junction: {most_important:?}");
    let jj: Vec<&Link> = links.iter().filter(|l| l.jj() && l.a != l.b).collect();
    let fe: Vec<&Link> = links.iter().filter(|l| !l.jj()).collect();
    let share = |v: &[f64], t: f64| {
        v.iter().filter(|x| **x < t).count() as f64 / v.len().max(1) as f64 * 100.0
    };
    for (label, f) in [
        ("centre to centre along the road (ds)", 0),
        ("edge to edge (length L used for the grade)", 1),
    ] {
        let mut v: Vec<f64> = jj
            .iter()
            .map(|l| if f == 0 { l.ds } else { l.len })
            .collect();
        println!(
            "  junction-to-junction links: {} ({:.1} km) {label}: median {:.1} m, p10 {:.1} m | share below 12.5 m {:.1} %, 25 m {:.1} %, 50 m {:.1} %",
            v.len(),
            jj.iter().map(|l| l.len).sum::<f64>() / 1000.0,
            quant(&mut v.clone(), 0.5),
            quant(&mut v, 0.1),
            share(&v, 12.5),
            share(&v, 25.0),
            share(&v, 50.0)
        );
    }
    let same = links.iter().filter(|l| l.a.is_some() && l.a == l.b).count();
    println!("  links from a junction to itself (dropped): {same}");
    let mut nn: Vec<f64> = Vec::new();
    for (i, a) in juncs.iter().enumerate() {
        let d = juncs
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != i)
            .map(|(_, b)| (a.pt.0 - b.pt.0).hypot(a.pt.1 - b.pt.1))
            .fold(f64::MAX, f64::min);
        nn.push(d);
    }
    println!(
        "  straight distance to the nearest other junction: median {:.1} m, p10 {:.1} m | share below 5 m {:.1} %, 12.5 m {:.1} %, 25 m {:.1} %, 50 m {:.1} %",
        quant(&mut nn.clone(), 0.5),
        quant(&mut nn.clone(), 0.1),
        share(&nn, 5.0),
        share(&nn, 12.5),
        share(&nn, 25.0),
        share(&nn, 50.0)
    );
    let mut lens: Vec<f64> = jj.iter().map(|l| l.len).collect();
    println!(
        "  links of length (edge to edge) clamped to 1 m (junction pieces touch): {}",
        lens.iter().filter(|x| **x <= 1.0 + 1e-9).count()
    );
    let _ = quant(&mut lens, 0.5);
    println!(
        "  links to a free end (dead end, map edge, strip end that is not a junction): {} ({:.1} km)",
        fe.len(),
        fe.iter().map(|l| l.len).sum::<f64>() / 1000.0
    );
    // ---------------- B
    println!(
        "\n#### junction study B. the height from the ground (grid {JN_GRID_M} m inside a circle; radii {JN_RADII:?} m; main choice R = {} m)",
        JN_RADII[JN_MAIN]
    );
    let col = |f: &dyn Fn(&Junc) -> f64| -> Vec<f64> { juncs.iter().map(f).collect() };
    println!("  median against mean:");
    for k in 0..3 {
        jn_line(
            &format!("|median - mean| R={} m", JN_RADII[k]),
            col(&|j| (j.med[k] - j.mean[k]).abs()),
            &[0.25, 0.5, 1.0],
        );
    }
    println!("  between radii (median):");
    for (a, b) in [(0, 1), (1, 2), (0, 2)] {
        jn_line(
            &format!("|med R={} - med R={}|", JN_RADII[a], JN_RADII[b]),
            col(&|j| (j.med[a] - j.med[b]).abs()),
            &[0.25, 0.5, 1.0],
        );
    }
    println!("  median against the single height at the junction point:");
    for k in 0..3 {
        jn_line(
            &format!("|median R={} m - point|", JN_RADII[k]),
            col(&|j| (j.med[k] - j.point_h).abs()),
            &[0.25, 0.5, 1.0],
        );
    }
    println!("  spread of the ground in the footprint (max - min), the terrain to cut and fill:");
    for k in 0..3 {
        jn_line(
            &format!("spread R={} m", JN_RADII[k]),
            col(&|j| j.spread[k]),
            &[2.0, 5.0, 10.0],
        );
    }
    {
        let mut v: Vec<f64> = Vec::new();
        for l in &links {
            if let Some(a) = l.a {
                v.push((l.g[0] - juncs[a].med[JN_MAIN]).abs());
            }
            if let Some(b) = l.b {
                v.push((l.g[l.g.len() - 1] - juncs[b].med[JN_MAIN]).abs());
            }
        }
        println!(
            "  the ground where the road arm leaves the junction footprint against the junction's median R={} m (cut or fill at the arm end if the junction is levelled to the median):",
            JN_RADII[JN_MAIN]
        );
        jn_line("|ground at the link end - median|", v, &[1.0, 2.0, 5.0]);
    }
    // today's planned heights
    let mut diff_today: Vec<f64> = Vec::new();
    let mut arm_spread: Vec<f64> = Vec::new();
    let mut diff_by_kind: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for j in &juncs {
        let mut zs: Vec<(usize, f64)> = j
            .arms
            .iter()
            .map(|a| {
                let l = &lines[a.line];
                (fam_rank(l.fam), jn_z(&strips[l.strip], l, a.station))
            })
            .collect();
        let best = zs.iter().map(|z| z.0).min().unwrap_or(5);
        let zm = zs
            .iter()
            .filter(|z| z.0 == best)
            .map(|z| z.1)
            .next()
            .unwrap_or(0.0);
        let d = (zm - j.med[JN_MAIN]).abs();
        diff_today.push(d);
        diff_by_kind.entry(j.kind).or_default().push(d);
        zs.sort_by(|a, b| a.1.total_cmp(&b.1));
        arm_spread.push(zs[zs.len() - 1].1 - zs[0].1);
    }
    println!(
        "  today's planned height of the most important road at the junction against the ground median R={} m:",
        JN_RADII[JN_MAIN]
    );
    jn_line("|planned - median|", diff_today, &[2.0, 5.0, 10.0]);
    for (k, v) in diff_by_kind {
        jn_line(&format!("  of which {k}"), v, &[2.0, 5.0, 10.0]);
    }
    jn_line(
        "today: planned heights of the arms disagree",
        arm_spread,
        &[0.5, 2.0, 5.0],
    );
    // ---------------- C
    let h0: Vec<f64> = juncs.iter().map(|j| j.med[JN_MAIN]).collect();
    println!(
        "\n#### junction study C. can neighbouring junctions be connected at their ground medians?"
    );
    println!(
        "  (length L = road between the junction edges: a through arm with a junction piece loses half the piece's length (level), a side arm starts at its port, a join without a piece loses nothing; L at least 1 m; grade = |median difference| / L)"
    );
    for (name, c) in [
        (
            "PROPOSED ceilings Asf/City 27 %, Grav 36 %, Mud 45 %",
            &CEIL_PROPOSED,
        ),
        (
            "TODAY's ceilings Asf/City 27 %, Grav 27 %, Mud 25.2 %",
            &CEIL_TODAY,
        ),
    ] {
        jn_over_stats(name, &jj, &h0, c);
    }
    // sensitivity: centre to centre length
    {
        let mut n_over = 0;
        for l in &jj {
            let dh = (h0[l.a.unwrap()] - h0[l.b.unwrap()]).abs();
            if dh > ceil_of(l.fam, &CEIL_PROPOSED) * l.ds.max(1.0) {
                n_over += 1;
            }
        }
        println!(
            "  sensitivity (proposed ceilings): with the length centre to centre (no level piece taken out) {n_over} of {} links are over",
            jj.len()
        );
    }
    // free-end links
    println!(
        "  links between a junction and a free end (cannot be infeasible), d with the junction end on its median and the other end free, proposed ceilings:"
    );
    {
        let mut items: Vec<(String, f64, f64)> = Vec::new();
        for l in &fe {
            let c = ceil_of(l.fam, &CEIL_PROPOSED);
            let (pa, pb) = match (l.a, l.b) {
                (Some(a), None) => (Some(h0[a]), None),
                (None, Some(b)) => (None, Some(h0[b])),
                _ => continue,
            };
            if let Some(d) = jn_d(l, c, pa, pb) {
                items.push((l.group.clone(), l.len, d));
            }
        }
        jn_group_rows("free-end links, one end at the junction median", &items);
        let items0: Vec<(String, f64, f64)> = fe
            .iter()
            .filter_map(|l| {
                jn_d(l, ceil_of(l.fam, &CEIL_PROPOSED), None, None)
                    .map(|d| (l.group.clone(), l.len, d))
            })
            .collect();
        jn_group_rows("the same links with both ends free (floor)", &items0);
    }
    // d tables for links that pass the test
    let passing: Vec<&Link> = jj
        .iter()
        .copied()
        .filter(|l| {
            (h0[l.a.unwrap()] - h0[l.b.unwrap()]).abs()
                <= ceil_of(l.fam, &CEIL_PROPOSED) * l.len + 1e-9
        })
        .collect();
    println!(
        "  links that pass the mean-grade test (proposed ceilings): {} of {} ({:.1} km of {:.1} km)",
        passing.len(),
        jj.len(),
        passing.iter().map(|l| l.len).sum::<f64>() / 1000.0,
        jj.iter().map(|l| l.len).sum::<f64>() / 1000.0
    );
    let d_report = |title: &str, set: &[&Link], h: &[f64], c: &Ceils| {
        let mut median_ends: Vec<(String, f64, f64)> = Vec::new();
        let mut today_pins: Vec<(String, f64, f64)> = Vec::new();
        let mut free: Vec<(String, f64, f64)> = Vec::new();
        let mut today_actual: Vec<(String, f64, f64)> = Vec::new();
        let mut none_me = 0;
        for l in set {
            let g = ceil_of(l.fam, c);
            let n = l.g.len();
            match jn_d(l, g, Some(h[l.a.unwrap()]), Some(h[l.b.unwrap()])) {
                Some(d) => median_ends.push((l.group.clone(), l.len, d)),
                None => none_me += 1,
            }
            if let Some(d) = jn_d(l, g, Some(l.zp[0]), Some(l.zp[n - 1])) {
                today_pins.push((l.group.clone(), l.len, d));
            }
            if let Some(d) = jn_d(l, g, None, None) {
                free.push((l.group.clone(), l.len, d));
            }
            let act = (1..n.saturating_sub(1))
                .filter(|k| !l.br[*k])
                .map(|k| (l.zp[k] - l.g[k]).abs())
                .fold(0.0, f64::max);
            today_actual.push((l.group.clone(), l.len, act));
        }
        println!(
            "\n  {title} ({} links; ends at the junction heights not joinable: {none_me})",
            set.len()
        );
        jn_group_rows("d with both ends on the junction heights", &median_ends);
        jn_group_rows(
            "same links, ends at today's planned heights of that road (min d, same ceiling)",
            &today_pins,
        );
        jn_group_rows(
            "same links, today's planned profile: largest |planned - ground| (not a minimum)",
            &today_actual,
        );
        jn_group_rows("same links, both ends free (floor)", &free);
    };
    d_report(
        "d for links that pass the test, proposed ceilings, junctions at the ground median",
        &passing,
        &h0,
        &CEIL_PROPOSED,
    );
    // ---------------- D
    println!(
        "\n#### junction study D. the repair rule: {JN_ROUNDS} rounds, links in a fixed order, move = excess + {JN_MARGIN_M} m shared by mobility; importance: mobility {JN_RANK_RATIO}^rank (Asf1 rank 0 ... Mud rank 5, most important road at the junction)"
    );
    let mut repaired: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for (cname, c) in [("PROPOSED", &CEIL_PROPOSED), ("TODAY", &CEIL_TODAY)] {
        let cons: Vec<(usize, usize, f64)> = jj
            .iter()
            .map(|l| (l.a.unwrap(), l.b.unwrap(), ceil_of(l.fam, c) * l.len))
            .collect();
        let over0 = jn_over(&h0, &cons).len();
        println!(
            "\n  ceilings {cname}: {} links, {over0} over before the repair",
            cons.len()
        );
        let comps = jn_components(nj, &cons);
        let mut mm: Vec<(f64, usize, usize)> = Vec::new();
        for comp in &comps {
            let set: BTreeSet<usize> = comp.iter().copied().collect();
            let cc: Vec<(usize, usize, f64)> = cons
                .iter()
                .copied()
                .filter(|c| set.contains(&c.0))
                .collect();
            mm.push((jn_minimax(comp, &cc, &h0), comp.len(), cc.len()));
        }
        let mut dstar: Vec<f64> = mm.iter().map(|x| x.0).collect();
        println!(
            "  reference, whole-network minimax per connected component of the junction graph (smallest possible largest move): {} components, {} need any move; delta* max {:.2} m, p90 {:.2} m; components with delta* > 1 m {}, > 2 m {}, > 5 m {}",
            comps.len(),
            mm.iter().filter(|x| x.0 > 1e-6).count(),
            quant(&mut dstar, 1.0),
            quant(&mut dstar, 0.9),
            mm.iter().filter(|x| x.0 > 1.0).count(),
            mm.iter().filter(|x| x.0 > 2.0).count(),
            mm.iter().filter(|x| x.0 > 5.0).count()
        );
        let biggest = mm.iter().map(|x| x.1).max().unwrap_or(0);
        println!("  largest component: {biggest} junctions");
        for (wname, mob) in [
            ("equal weights", vec![1.0; nj]),
            (
                "by importance",
                juncs
                    .iter()
                    .map(|j| JN_RANK_RATIO.powi(j.rank as i32))
                    .collect(),
            ),
        ] {
            for rounds in [JN_ROUNDS, 500] {
                let h = jn_relax(&h0, &cons, &mob, rounds);
                let still = jn_over(&h, &cons);
                let mut resid: Vec<f64> = still
                    .iter()
                    .map(|i| (h[cons[*i].1] - h[cons[*i].0]).abs() - cons[*i].2)
                    .collect();
                let mv: Vec<f64> = (0..nj).map(|i| (h[i] - h0[i]).abs()).collect();
                let moved: Vec<f64> = mv.iter().copied().filter(|x| *x > 1e-6).collect();
                println!(
                    "  {wname:14} {rounds:3} rounds: links still over by more than {JN_TOL_M} m: {} (worst {:.3} m) | junctions moved {} of {nj} | move m: p50 {:.2} p90 {:.2} max {:.2}; >1 m {}, >2 m {}, >5 m {} | largest move vs the minimax bound of its component: see below",
                    still.len(),
                    quant(&mut resid, 1.0),
                    moved.len(),
                    quant(&mut moved.clone(), 0.5),
                    quant(&mut moved.clone(), 0.9),
                    quant(&mut moved.clone(), 1.0),
                    moved.iter().filter(|x| **x > 1.0).count(),
                    moved.iter().filter(|x| **x > 2.0).count(),
                    moved.iter().filter(|x| **x > 5.0).count()
                );
                if rounds == JN_ROUNDS {
                    // against the minimax
                    let mut worse = 0;
                    for (ci, comp) in comps.iter().enumerate() {
                        let mx = comp.iter().map(|j| mv[*j]).fold(0.0, f64::max);
                        if mx > mm[ci].0 + 0.5 {
                            worse += 1;
                        }
                    }
                    println!(
                        "      components whose largest move exceeds the minimax bound by more than 0.5 m: {worse} of {}",
                        comps.len()
                    );
                    if cname == "PROPOSED" {
                        repaired.insert(
                            if wname == "equal weights" {
                                "equal"
                            } else {
                                "importance"
                            },
                            h.clone(),
                        );
                        // clusters that did not converge
                        if !still.is_empty() {
                            let ov: BTreeSet<usize> = still
                                .iter()
                                .flat_map(|i| [cons[*i].0, cons[*i].1])
                                .collect();
                            let sub: Vec<(usize, usize, f64)> =
                                still.iter().map(|i| cons[*i]).collect();
                            let mut cl = jn_components(nj, &sub);
                            cl.sort_by_key(|c| std::cmp::Reverse(c.len()));
                            println!(
                                "      {} junctions in unresolved links; five largest clusters:",
                                ov.len()
                            );
                            for c in cl.iter().take(5) {
                                let (sx, sy) = c.iter().fold((0.0, 0.0), |a, j| {
                                    (a.0 + juncs[*j].pt.0, a.1 + juncs[*j].pt.1)
                                });
                                let fams: BTreeSet<String> = c
                                    .iter()
                                    .flat_map(|j| {
                                        juncs[*j]
                                            .arms
                                            .iter()
                                            .map(|a| format!("{:?}", lines[a.line].fam))
                                    })
                                    .collect();
                                let kinds: BTreeSet<&str> =
                                    c.iter().map(|j| juncs[*j].kind).collect();
                                let worst = still
                                    .iter()
                                    .filter(|i| c.contains(&cons[**i].0))
                                    .map(|i| (h[cons[*i].1] - h[cons[*i].0]).abs() - cons[*i].2)
                                    .fold(0.0, f64::max);
                                let mmed = c.iter().map(|j| h0[*j]).fold(f64::MIN, f64::max)
                                    - c.iter().map(|j| h0[*j]).fold(f64::MAX, f64::min);
                                println!(
                                    "        {} junctions near ({:.0},{:.0}), families {fams:?}, kinds {kinds:?}, worst residual {worst:.2} m, medians range {mmed:.1} m",
                                    c.len(),
                                    sx / c.len() as f64,
                                    sy / c.len() as f64
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    // sensitivity: junctions whose link is shorter than MERGE_L are one junction
    {
        const MERGE_L: f64 = 3.0;
        let mut rep: Vec<usize> = (0..nj).collect();
        fn root(r: &mut [usize], x: usize) -> usize {
            let mut y = x;
            while r[y] != y {
                y = r[y];
            }
            y
        }
        for l in &jj {
            if l.len <= MERGE_L {
                let (a, b) = (root(&mut rep, l.a.unwrap()), root(&mut rep, l.b.unwrap()));
                if a != b {
                    rep[a.max(b)] = a.min(b);
                }
            }
        }
        let rootv: Vec<usize> = (0..nj).map(|i| root(&mut rep, i)).collect();
        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, r) in rootv.iter().enumerate() {
            members.entry(*r).or_default().push(i);
        }
        let merged_groups = members.values().filter(|m| m.len() > 1).count();
        let merged_juncs: usize = members.values().filter(|m| m.len() > 1).map(Vec::len).sum();
        let mut hm = h0.clone();
        let mut rank = vec![5usize; nj];
        for (r, m) in &members {
            let mut v: Vec<f64> = m.iter().map(|i| h0[*i]).collect();
            hm[*r] = jn_med(&mut v);
            rank[*r] = m.iter().map(|i| juncs[*i].rank).min().unwrap_or(5);
        }
        println!(
            "\n  sensitivity: junctions joined by a link of {MERGE_L} m or less (edge to edge) are one junction at the median of their medians: {merged_juncs} junctions in {merged_groups} groups, {} junctions left",
            members.len()
        );
        for (cname, c) in [("PROPOSED", &CEIL_PROPOSED), ("TODAY", &CEIL_TODAY)] {
            let cons: Vec<(usize, usize, f64)> = jj
                .iter()
                .map(|l| {
                    (
                        rootv[l.a.unwrap()],
                        rootv[l.b.unwrap()],
                        ceil_of(l.fam, c) * l.len,
                    )
                })
                .filter(|c| c.0 != c.1)
                .collect();
            let over0 = jn_over(&hm, &cons).len();
            for (wname, mob) in [
                ("equal", vec![1.0; nj]),
                (
                    "importance",
                    rank.iter()
                        .map(|r| JN_RANK_RATIO.powi(*r as i32))
                        .collect::<Vec<f64>>(),
                ),
            ] {
                let h = jn_relax(&hm, &cons, &mob, JN_ROUNDS);
                let still = jn_over(&h, &cons).len();
                let moved: Vec<f64> = members
                    .keys()
                    .map(|i| (h[*i] - hm[*i]).abs())
                    .filter(|x| *x > 1e-6)
                    .collect();
                println!(
                    "    {cname} ceilings, {wname:10}: links {} , over before {over0}, after {JN_ROUNDS} rounds {still} | junctions moved {} | move m p50 {:.2} p90 {:.2} max {:.2}; >1 m {}, >2 m {}, >5 m {}",
                    cons.len(),
                    moved.len(),
                    quant(&mut moved.clone(), 0.5),
                    quant(&mut moved.clone(), 0.9),
                    quant(&mut moved.clone(), 1.0),
                    moved.iter().filter(|x| **x > 1.0).count(),
                    moved.iter().filter(|x| **x > 2.0).count(),
                    moved.iter().filter(|x| **x > 5.0).count()
                );
            }
        }
    }
    // how far the repaired junctions are from the ground median, and the d table
    for (name, h) in &repaired {
        let dist: Vec<f64> = (0..nj).map(|i| (h[i] - h0[i]).abs()).collect();
        jn_line(
            &format!("repair '{name}': |junction height - ground median|, all junctions"),
            dist,
            &[1.0, 2.0, 5.0],
        );
        let cons: Vec<(usize, usize, f64)> = jj
            .iter()
            .map(|l| {
                (
                    l.a.unwrap(),
                    l.b.unwrap(),
                    ceil_of(l.fam, &CEIL_PROPOSED) * l.len,
                )
            })
            .collect();
        let bad: BTreeSet<usize> = jn_over(h, &cons).into_iter().collect();
        let ok: Vec<&Link> = jj
            .iter()
            .copied()
            .enumerate()
            .filter(|(i, _)| !bad.contains(i))
            .map(|(_, l)| l)
            .collect();
        d_report(
            &format!(
                "repair '{name}': d for all links that are legal after the repair (proposed ceilings; {} links left out)",
                bad.len()
            ),
            &ok,
            h,
            &CEIL_PROPOSED,
        );
    }
    // today's pinned ends against the repaired heights
    println!(
        "\n  how close to the ground are the pinned track ends: today's other-road planned height against the ground median at that junction, and the repaired junction height against the same median"
    );
    {
        let mut today: Vec<f64> = Vec::new();
        let mut rep: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for (ji, j) in juncs.iter().enumerate() {
            // arms that are track ends: today pinned to the most important other road
            for a in &j.arms {
                let l = &lines[a.line];
                if !l.track() || a.end.is_none() {
                    continue;
                }
                // owner height: the planned height of the most important arm that is not this strip
                let owner = j
                    .arms
                    .iter()
                    .filter(|o| o.line != a.line)
                    .min_by_key(|o| fam_rank(fam_of(o)));
                let Some(o) = owner else { continue };
                let ol = &lines[o.line];
                let z = jn_z(&strips[ol.strip], ol, o.station);
                today.push((z - h0[ji]).abs());
                for (name, h) in &repaired {
                    rep.entry(name).or_default().push((h[ji] - h0[ji]).abs());
                }
            }
        }
        jn_line(
            "today: |owner's planned height - ground median|, track ends at junctions",
            today,
            &[2.0, 5.0, 10.0],
        );
        for (k, v) in rep {
            jn_line(
                &format!("repair '{k}': |junction height - ground median|, same ends"),
                v,
                &[2.0, 5.0, 10.0],
            );
        }
    }
    junction_places(strips, base, &lines, &juncs, &links, &h0, &repaired);
    println!(
        "\n#### junction study done {:.1} s",
        t0.elapsed().as_secs_f64()
    );
}

fn junction_places(
    strips: &[DStrip],
    _base: &Heightmap,
    lines: &[Line],
    juncs: &[Junc],
    links: &[Link],
    h0: &[f64],
    repaired: &BTreeMap<&str, Vec<f64>>,
) {
    println!("\n#### junction study E. places by hand");
    let desc = |j: &Junc| -> String {
        j.arms
            .iter()
            .map(|a| {
                let l = &lines[a.line];
                format!(
                    "{:?}{}[strip {} s={:.0}/{:.0} z={:.1}]",
                    l.fam,
                    match a.end {
                        Some(e) => format!(" end{e}"),
                        None => " thru".to_string(),
                    },
                    l.strip,
                    a.station,
                    l.len,
                    jn_z(&strips[l.strip], l, a.station)
                )
            })
            .collect::<Vec<_>>()
            .join(" ; ")
    };
    let places: [(&str, (f64, f64), f64); 3] = [
        ("E1 upper end of the Klingerweg", (3443.0, 3531.0), 45.0),
        ("E2 cluster near (4330, 5455)", (4330.0, 5455.0), 60.0),
        ("E3 dense cluster near (6173, 5641)", (6173.0, 5641.0), 60.0),
    ];
    for (name, c, r) in places {
        println!(
            "\n  == {name}: junctions within {r} m of ({:.0},{:.0})",
            c.0, c.1
        );
        let near: Vec<usize> = (0..juncs.len())
            .filter(|i| (juncs[*i].pt.0 - c.0).hypot(juncs[*i].pt.1 - c.1) <= r)
            .collect();
        for &i in &near {
            let j = &juncs[i];
            let rep: Vec<String> = repaired
                .iter()
                .map(|(k, h)| format!("{k} {:.1}", h[i]))
                .collect();
            println!(
                "    J{i} ({:.1},{:.1}) {} | median R6/10/15 {:.1}/{:.1}/{:.1} point {:.1} | spread R6/10/15 {:.1}/{:.1}/{:.1} | repaired {} | arms: {}",
                j.pt.0,
                j.pt.1,
                j.kind,
                j.med[0],
                j.med[1],
                j.med[2],
                j.point_h,
                j.spread[0],
                j.spread[1],
                j.spread[2],
                rep.join(", "),
                desc(j)
            );
        }
        let set: BTreeSet<usize> = near.iter().copied().collect();
        let mut outside: BTreeSet<usize> = BTreeSet::new();
        for l in links.iter().filter(|l| {
            l.a.is_some_and(|a| set.contains(&a)) || l.b.is_some_and(|b| set.contains(&b))
        }) {
            for j in [l.a, l.b].into_iter().flatten() {
                if !set.contains(&j) {
                    outside.insert(j);
                }
            }
        }
        for &i in &outside {
            let j = &juncs[i];
            println!(
                "    (neighbour outside the radius) J{i} ({:.1},{:.1}) {} | median R6/10/15 {:.1}/{:.1}/{:.1} | spread R10 {:.1} | repaired {} | arms: {}",
                j.pt.0,
                j.pt.1,
                j.kind,
                j.med[0],
                j.med[1],
                j.med[2],
                j.spread[1],
                repaired
                    .iter()
                    .map(|(k, h)| format!("{k} {:.1}", h[i]))
                    .collect::<Vec<_>>()
                    .join(", "),
                desc(j)
            );
        }
        for l in links.iter().filter(|l| {
            l.a.is_some_and(|a| set.contains(&a)) || l.b.is_some_and(|b| set.contains(&b))
        }) {
            let c27 = ceil_of(l.fam, &CEIL_PROPOSED);
            let line = &lines[l.line];
            match (l.a, l.b) {
                (Some(a), Some(b)) => {
                    let dh = h0[b] - h0[a];
                    let need = dh.abs() / l.len;
                    println!(
                        "    link strip {} {:?} J{a}->J{b} stations {:.0}..{:.0} L {:.1} m, medians {:.1} -> {:.1}, needs {:.0} % (ceiling {:.0} %, today's {:.1} %) excess {:.2} m; ground at the link ends {:.1}/{:.1}, today's planned {:.1}/{:.1}",
                        line.strip,
                        l.fam,
                        l.from,
                        l.to,
                        l.len,
                        h0[a],
                        h0[b],
                        need * 100.0,
                        c27 * 100.0,
                        ceil_of(l.fam, &CEIL_TODAY) * 100.0,
                        (dh.abs() - c27 * l.len).max(0.0),
                        l.g[0],
                        l.g[l.g.len() - 1],
                        l.zp[0],
                        l.zp[l.zp.len() - 1]
                    );
                    for g in [0.27, 0.36, 0.45] {
                        let d = jn_d(l, g, Some(h0[a]), Some(h0[b]));
                        let dp = jn_d(l, g, Some(l.zp[0]), Some(l.zp[l.zp.len() - 1]));
                        let df = jn_d(l, g, None, None);
                        println!(
                            "        d at {:.0} %: ends on medians {} | ends at today's planned {} | free {}",
                            g * 100.0,
                            d.map_or("not joinable".to_string(), |x| format!("{x:.2} m")),
                            dp.map_or("not joinable".to_string(), |x| format!("{x:.2} m")),
                            df.map_or("not joinable".to_string(), |x| format!("{x:.2} m"))
                        );
                    }
                    for (k, h) in repaired {
                        println!(
                            "        repaired '{k}': heights {:.1} -> {:.1} (needs {:.0} %), d at the ceiling {}",
                            h[a],
                            h[b],
                            (h[b] - h[a]).abs() / l.len * 100.0,
                            jn_d(l, c27, Some(h[a]), Some(h[b]))
                                .map_or("not joinable".to_string(), |x| format!("{x:.2} m"))
                        );
                    }
                }
                (a, b) => {
                    let (end, j) = match (a, b) {
                        (Some(j), None) => (l.g.len() - 1, j),
                        (None, Some(j)) => (0, j),
                        _ => continue,
                    };
                    let _ = end;
                    println!(
                        "    free-end link strip {} {:?} from J{j} stations {:.0}..{:.0} L {:.1} m; median {:.1}",
                        line.strip, l.fam, l.from, l.to, l.len, h0[j]
                    );
                }
            }
        }
    }
    // the Klingerweg
    println!("\n  == E1 the Klingerweg, every link of the strip");
    if let Some(li) = lines
        .iter()
        .position(|l| l.ids.iter().any(|i| i == KLINGER))
    {
        let line = &lines[li];
        println!(
            "    strip {} {:?}, {:.0} m, {} joints",
            line.strip,
            line.fam,
            line.len,
            line.jp.len()
        );
        for l in links.iter().filter(|l| l.line == li) {
            let pa = l.a.map(|a| h0[a]);
            let pb = l.b.map(|b| h0[b]);
            println!(
                "    link stations {:.0}..{:.0} (L {:.0} m) ends: {:?} / {:?}, ground at the ends {:.1} / {:.1}, junction medians {:?} / {:?}, today's planned {:.1} / {:.1}",
                l.from,
                l.to,
                l.len,
                l.a.map(|a| juncs[a].pt),
                l.b.map(|b| juncs[b].pt),
                l.g[0],
                l.g[l.g.len() - 1],
                pa,
                pb,
                l.zp[0],
                l.zp[l.zp.len() - 1]
            );
            for g in [0.27, 0.36, 0.45, 0.60] {
                let d = jn_d(l, g, pa, pb);
                let dp = jn_d(l, g, Some(l.zp[0]), Some(l.zp[l.zp.len() - 1]));
                let df = jn_d(l, g, None, None);
                println!(
                    "      d at {:.0} %: ends on junction medians (free where no junction) {} | ends at today's planned {} | free {}",
                    g * 100.0,
                    d.map_or("not joinable".to_string(), |x| format!("{x:.2} m")),
                    dp.map_or("not joinable".to_string(), |x| format!("{x:.2} m")),
                    df.map_or("not joinable".to_string(), |x| format!("{x:.2} m"))
                );
            }
        }
    } else {
        println!("    Klingerweg strip not found");
    }
}

/// Site 20 of the Berchtesgaden example: the roundabout of Berchtesgaden town (latitude, longitude).
const RING_SITE: (f64, f64) = (47.626_173, 12.994_013);

/// The roundabouts: how many the graph has, how many are placed as a ring, the planes, and, with
/// `RING_RENDER=<dir>`, top-down pictures of site 20 before and after the shaping.
fn ring_report(
    features: &[naves_core::features::Feature],
    net: &naves_core::roadplace::PlacedNetwork,
    junctions: &Junctions,
    base: &Heightmap,
    shaped: &Heightmap,
    frame: &MapGeo,
    catalog: &naves_core::catalog::PieceCatalog,
) {
    // the rings of OpenStreetMap as the plain graph has them: the small ones became crossings in the build;
    // a ring with a bridge that had no room to be one is no ring here but is in the build (it is listed
    // with the placed ones)
    let found = naves_core::roadnet::rings(&naves_core::roadnet::build_graph(features));
    let small = |r: &naves_core::roadnet::Ring| {
        catalog
            .tightest_arc(r.family)
            .is_none_or(|tightest| r.radius < tightest)
    };
    println!(
        "RINGS in the OpenStreetMap graph {}, turned into crossings {}, placed as rings in the build {}",
        found.len(),
        found.iter().filter(|r| small(r)).count(),
        net.rings.len()
    );
    for ring in &found {
        println!(
            "RING found at ({:.0}, {:.0}) {:?} radius {:.1} m, tightest arc {} m: {}",
            ring.centre.0,
            ring.centre.1,
            ring.family,
            ring.radius,
            catalog
                .tightest_arc(ring.family)
                .map_or("none".to_string(), |t| format!("{t:.1}")),
            if small(ring) {
                "too small, a crossing"
            } else {
                "a ring"
            }
        );
    }
    let mut tilts: Vec<f64> = junctions
        .rings
        .iter()
        .map(|r| r.gradient.0.hypot(r.gradient.1))
        .collect();
    tilts.sort_by(f64::total_cmp);
    if let (Some(low), Some(high)) = (tilts.first(), tilts.last()) {
        println!(
            "RINGS tilt min {:.1} % median {:.1} % max {:.1} %",
            low * 100.0,
            tilts[tilts.len() / 2] * 100.0,
            high * 100.0
        );
    }
    for plane in &junctions.rings {
        println!(
            "RING at ({:.0}, {:.0}) radius {:.1} m height {:.1} m tilt {:.1} % towards ({:+.3}, {:+.3}) stretches {}",
            plane.at.0,
            plane.at.1,
            plane.radius,
            plane.height,
            plane.gradient.0.hypot(plane.gradient.1) * 100.0,
            plane.gradient.0,
            plane.gradient.1,
            plane.stretches.len()
        );
    }
    let Ok((x, y)) = frame.to_map(RING_SITE.0, RING_SITE.1) else {
        println!("RING site 20 lies outside the frame");
        return;
    };
    let nearest = junctions.rings.iter().min_by(|a, b| {
        let d = |r: &naves_core::junctions::RingPlane| (r.at.0 - x).hypot(r.at.1 - y);
        d(a).total_cmp(&d(b))
    });
    match nearest {
        Some(plane) => println!(
            "RING site 20 at map ({x:.0}, {y:.0}): nearest ring at ({:.0}, {:.0}) {:.0} m away, radius {:.1} m, tilt {:.1} % ({:+.3}, {:+.3}), height {:.1} m",
            plane.at.0,
            plane.at.1,
            (plane.at.0 - x).hypot(plane.at.1 - y),
            plane.radius,
            plane.gradient.0.hypot(plane.gradient.1) * 100.0,
            plane.gradient.0,
            plane.gradient.1,
            plane.height
        ),
        None => println!("RING site 20 at map ({x:.0}, {y:.0}): no ring placed"),
    }
    let Ok(dir) = std::env::var("RING_RENDER") else {
        return;
    };
    // site 20, and the nearest placed ring (or the place in RING_AT=x,y, to look at the same ground without rings)
    let ring_at = nearest.map(|r| r.at).or_else(|| {
        let at = std::env::var("RING_AT").ok()?;
        let (a, b) = at.split_once(',')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    });
    let mut places = vec![("site20", (x, y))];
    places.extend(ring_at.map(|at| ("ring", at)));
    let half = 70.0;
    for ((place, (cx, cy)), (name, heightmap)) in places
        .iter()
        .flat_map(|p| [(p, ("before", base)), (p, ("after", shaped))])
    {
        for (overlay, label) in [(Overlay::Hillshade, "hillshade"), (Overlay::Slope, "slope")] {
            let request = RenderRequest {
                x0: cx - half,
                y0: cy - half,
                x1: cx + half,
                y1: cy + half,
                px: 840,
                overlay,
            };
            let Ok(mut picture) = render_topdown(heightmap, &request, None, None) else {
                continue;
            };
            // the road pieces as lines: the ring and what joins it
            let scale = 840.0 / (2.0 * half);
            let pixel = |p: (f64, f64)| ((p.0 - (cx - half)) * scale, ((cy + half) - p.1) * scale);
            for road in &net.roads {
                let colour = image::Rgba([230, 40, 40, 255]);
                let (a, b) = (
                    pixel((road.start.x, road.start.y)),
                    pixel((road.end.x, road.end.y)),
                );
                for i in 0..=40 {
                    let t = f64::from(i) / 40.0;
                    let (px, py) = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                    if px >= 0.0 && py >= 0.0 && px < 840.0 && py < 840.0 {
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "checked to lie inside the picture"
                        )]
                        picture.put_pixel(px as u32, py as u32, colour);
                    }
                }
            }
            let file = format!("{dir}/{place}-{name}-{label}.png");
            match picture.save(&file) {
                Ok(()) => println!("RING picture {file}"),
                Err(e) => println!("RING picture {file} failed: {e}"),
            }
        }
    }
}

/// For each bridge over a road: the deck against the ground at each of its two ends, the road below against the
/// ground at its own point at the crossing (the point the clearance is measured at), the steepest grade of each of the two roads within 100 m of the crossing against its ceiling, the
/// `road_grade` excesses within 100 m and the deepest cut of either road below its original ground there.
fn crossing_report(
    net: &naves_core::roadplace::PlacedNetwork,
    profiles: &naves_core::profile::Profiles,
    graph: &naves_core::roadnet::RoadGraph,
    base: &Heightmap,
    junctions: &Junctions,
) {
    const NEAR_M: f64 = 100.0;
    let ceilings = naves_core::profile::segment_ceilings(net, base, junctions).expect("the model");
    let at_meeting = ceilings
        .iter()
        .flat_map(|c| &c.segments)
        .filter(|s| (s.ceiling - naves_core::profile::MEETING_GRADE).abs() < 1e-12)
        .count();
    println!(
        "CEILINGS {} segments, {at_meeting} of them at the meeting grade",
        ceilings.iter().map(|c| c.segments.len()).sum::<usize>()
    );
    let ground = |x: f64, y: f64| f64::from(base.sample(x, y).height);
    let on = |strip: &RoadStrip, k: usize, id: &str| {
        strip
            .slots
            .get(k)
            .is_some_and(|r| net.roads[*r].slot.stretch.split('|').any(|p| p == id))
    };
    // the strip, segment and fraction of the stretch `id` nearest `at`, within its half width and 5 m: the segment
    // `measure_clearances` measures on
    let nearest = |id: &str, at: (f64, f64)| {
        let mut best: Option<(f64, usize, usize, f64)> = None;
        for (si, strip) in profiles.strips.iter().enumerate() {
            for (k, w) in strip.joints.windows(2).enumerate() {
                if !on(strip, k, id) {
                    continue;
                }
                let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 1e-12 {
                    (((at.0 - w[0].0) * dx + (at.1 - w[0].1) * dy) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let off = (at.0 - w[0].0 - t * dx).hypot(at.1 - w[0].1 - t * dy);
                if off <= strip.half_width + 5.0 && best.is_none_or(|b| off < b.0) {
                    best = Some((off, si, k, t));
                }
            }
        }
        best
    };
    for c in naves_core::roadnet::over_crossings(graph) {
        let (Some(up), Some(low)) = (graph.stretches.get(c.upper), graph.stretches.get(c.lower))
        else {
            continue;
        };
        let (Some((_, us, uk, ut)), Some((_, ls, lk, lt))) =
            (nearest(&up.id, c.at), nearest(&low.id, c.at))
        else {
            println!("CROSSING ({:.0}, {:.0}) not placed", c.at.0, c.at.1);
            continue;
        };
        // the height of a strip at segment `k`, `t` of the way, and the ground under that point
        let surface = |si: usize, k: usize, t: f64| {
            let j = &profiles.strips[si].joints;
            let (x, y) = (
                j[k].0 + t * (j[k + 1].0 - j[k].0),
                j[k].1 + t * (j[k + 1].1 - j[k].1),
            );
            (j[k].2 + t * (j[k + 1].2 - j[k].2), ground(x, y), (x, y))
        };
        // the deck's ends: the two ends of its run of bridge segments
        let strip = &profiles.strips[us];
        let (mut first, mut last) = (uk, uk);
        while first > 0 && strip.bridge.get(first - 1).copied().unwrap_or(false) {
            first -= 1;
        }
        while strip.bridge.get(last + 1).copied().unwrap_or(false) {
            last += 1;
        }
        let (a, b) = (strip.joints[first], strip.joints[last + 1]);
        let (ga, gb) = (ground(a.0, a.1), ground(b.0, b.1));
        let (deck, _, _) = surface(us, uk, ut);
        let (below, below_ground, at) = surface(ls, lk, lt);
        println!(
            "CROSSING ({:.0}, {:.0}) deck {deck:.2} m: {:+.2} m against the ground {ga:.2} at its end ({:.0}, {:.0}), {:+.2} m against {gb:.2} at ({:.0}, {:.0}); road below {below:.2} m at ({:.1}, {:.1}): {:+.2} m against its ground {below_ground:.2}",
            c.at.0,
            c.at.1,
            deck - ga,
            a.0,
            a.1,
            deck - gb,
            b.0,
            b.1,
            at.0,
            at.1,
            below - below_ground
        );
        let near = |p: (f64, f64, f64)| (p.0 - c.at.0).hypot(p.1 - c.at.1) <= NEAR_M;
        for (role, si) in [("bridge's road", us), ("road below", ls)] {
            let strip = &profiles.strips[si];
            let Some(chain) = ceilings.iter().find(|ch| ch.roads == strip.slots) else {
                println!("CROSSING   {role}: no ceilings");
                continue;
            };
            // the steepest grade and the one nearest its ceiling
            let mut steepest: Option<(f64, f64, (f64, f64))> = None;
            let mut tightest: Option<(f64, f64, (f64, f64))> = None;
            for seg in &chain.segments {
                let (from, to) = (strip.joints[seg.from], strip.joints[seg.to]);
                if !near(from) && !near(to) {
                    continue;
                }
                let grade = (to.2 - from.2) / seg.run;
                let entry = (grade.abs(), seg.ceiling, (from.0, from.1));
                if steepest.is_none_or(|s| entry.0 > s.0) {
                    steepest = Some(entry);
                }
                if tightest.is_none_or(|s| entry.0 - entry.1 > s.0 - s.1) {
                    tightest = Some(entry);
                }
            }
            let cut = strip
                .joints
                .iter()
                .filter(|j| near(**j))
                .map(|j| (ground(j.0, j.1) - j.2, (j.0, j.1)))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let (Some(s), Some(t)) = (steepest, tightest) {
                println!(
                    "CROSSING   {role}: steepest {:.1} % (ceiling {:.1} %) at ({:.0}, {:.0}); nearest its ceiling {:.1} % of {:.1} % at ({:.0}, {:.0}); deepest cut {:.2} m at ({:.0}, {:.0})",
                    s.0 * 100.0,
                    s.1 * 100.0,
                    s.2.0,
                    s.2.1,
                    t.0 * 100.0,
                    t.1 * 100.0,
                    t.2.0,
                    t.2.1,
                    cut.map_or(f64::NAN, |c| c.0),
                    cut.map_or(f64::NAN, |c| c.1.0),
                    cut.map_or(f64::NAN, |c| c.1.1),
                );
            }
        }
        for e in profiles
            .excesses
            .iter()
            .filter(|e| (e.at.0 - c.at.0).hypot(e.at.1 - c.at.1) <= NEAR_M)
        {
            println!(
                "CROSSING   road_grade {:?} at ({:.0}, {:.0}): {:.2} % against {:.2} %",
                e.kind,
                e.at.0,
                e.at.1,
                e.grade * 100.0,
                e.limit * 100.0
            );
        }
    }
}

/// The figures the spec's "How it is judged" names that no other line has: the turn of the bridge ends against the
/// road that goes on, what the bridges are built from, and how far the placed pieces lie from the line of the graph.
fn judging_figures(
    graph: &naves_core::roadnet::RoadGraph,
    net: &naves_core::roadplace::PlacedNetwork,
    bridges: &[naves_core::bridgekind::BridgeFit],
) {
    use naves_core::bridgekind::BridgeKind;
    let percentile = |v: &mut Vec<f64>, q: f64| -> f64 {
        v.sort_by(f64::total_cmp);
        v.get(((v.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    // the direction in which a stretch leaves a node
    let leaving = |s: &naves_core::roadnet::Stretch, at_start: bool| -> Option<(f64, f64)> {
        let (a, b) = if at_start {
            (*s.points.first()?, *s.points.get(1)?)
        } else {
            (
                *s.points.last()?,
                *s.points.get(s.points.len().checked_sub(2)?)?,
            )
        };
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        (len > 0.0).then(|| ((b.0 - a.0) / len, (b.1 - a.1) / len))
    };
    // bridge ends: where exactly one other stretch meets the deck, its turn against the deck's direction
    let mut turns = Vec::new();
    for (i, deck) in graph.stretches.iter().enumerate().filter(|(_, s)| s.bridge) {
        for at_start in [true, false] {
            let node = if at_start { deck.start } else { deck.end };
            let others: Vec<(usize, bool)> = graph
                .stretches
                .iter()
                .enumerate()
                .flat_map(|(j, s)| [(j, s.start == node), (j, s.end == node)])
                .filter(|(j, here)| *here && *j != i)
                .map(|(j, _)| (j, graph.stretches.get(j).is_some_and(|s| s.start == node)))
                .collect();
            let [(j, other_at_start)] = others.as_slice() else {
                continue;
            };
            let (Some(d), Some(o)) = (
                leaving(deck, at_start),
                graph
                    .stretches
                    .get(*j)
                    .and_then(|s| leaving(s, *other_at_start)),
            ) else {
                continue;
            };
            // a road that goes on leaves the node opposite to the deck's direction
            let turn = (d.0 * o.1 - d.1 * o.0).atan2(-(d.0 * o.0 + d.1 * o.1));
            turns.push(turn.abs().to_degrees());
        }
    }
    println!(
        "BRIDGEENDTURN ends {} p50 {:.1} p95 {:.1} max {:.1} deg",
        turns.len(),
        percentile(&mut turns.clone(), 0.5),
        percentile(&mut turns.clone(), 0.95),
        percentile(&mut turns, 1.0)
    );
    let (mut model, mut curve, mut panels, mut embankment, mut fill) = (0, 0, 0, 0, 0);
    for b in bridges {
        match b.kind {
            BridgeKind::Model { .. } => model += 1,
            BridgeKind::Curve { .. } => curve += 1,
            BridgeKind::Panels { .. } => panels += 1,
            BridgeKind::Embankment | BridgeKind::Culvert { .. } => embankment += 1,
            BridgeKind::Fill => fill += 1,
        }
    }
    println!(
        "BRIDGEKINDS model {model} curve chain {curve} panel grid {panels} embankment {embankment} other {fill} of {}",
        bridges.len()
    );
    let by_id: BTreeMap<&str, &naves_core::roadnet::Stretch> =
        graph.stretches.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut gaps: Vec<f64> = net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece)
        .filter_map(|r| {
            let s = by_id.get(r.slot.stretch.as_str())?;
            s.points
                .windows(2)
                .map(|w| {
                    let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                    let l2 = dx * dx + dy * dy;
                    let t = if l2 > 0.0 {
                        (((r.end.x - w[0].0) * dx + (r.end.y - w[0].1) * dy) / l2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (r.end.x - w[0].0 - t * dx).hypot(r.end.y - w[0].1 - t * dy)
                })
                .min_by(f64::total_cmp)
        })
        .collect();
    let over_1m = gaps.iter().filter(|d| **d > 1.0).count();
    println!(
        "JOINTLINE pieces {} p50 {:.2} p95 {:.2} max {:.2} m, over 1 m {:.1} %",
        gaps.len(),
        percentile(&mut gaps.clone(), 0.5),
        percentile(&mut gaps.clone(), 0.95),
        percentile(&mut gaps, 1.0),
        100.0 * over_1m as f64 / gaps.len().max(1) as f64
    );
}

// =========================================================================================================
// The lots: the lines of the stage, and the figures of the spec's "How it is judged".
// =========================================================================================================

/// How far from a smoothed lot a violation still counts as near it, in metres (the spec's "within 50 m of a lot").
const NEAR_LOT_M: f64 = 50.0;

/// The 95th percentile by the nearest-rank rule, as `lot::percentile95` computes it (0 for an empty list).
fn percentile95(values: &mut Vec<f64>) -> f64 {
    values.retain(|value| value.is_finite());
    values.sort_by(f64::total_cmp);
    let rank = (values.len() * 95).div_ceil(100);
    rank.checked_sub(1)
        .and_then(|index| values.get(index))
        .copied()
        .unwrap_or(0.0)
}

/// `LOT_OUTCOME <kind> <outcome> <form or reason> <count>`, one line per kind and outcome that occurs.
fn lot_outcome_lines(report: &LotReport) -> Vec<String> {
    report
        .counts()
        .outcomes
        .iter()
        .map(|(kind, outcome, number)| {
            let detail = match outcome {
                Outcome::Smoothed { form } => form.id(),
                _ => outcome.reason().unwrap_or(""),
            };
            format!(
                "LOT_OUTCOME {} {} {detail} {number}",
                kind.id(),
                outcome.id()
            )
        })
        .collect()
}

/// `LOT_ROADS removed <n> <m> m, access cut <n>, junctions removed <n>`.
fn lot_roads_line(clean: &CleanReport) -> String {
    let metres: f64 = clean.lot_roads.iter().map(|dropped| dropped.length_m).sum();
    format!(
        "LOT_ROADS removed {} {metres:.0} m, access cut {}, junctions removed {}",
        clean.lot_roads.len(),
        clean.lot_access.len(),
        clean.junctions_in_lots
    )
}

/// The smoothed lots of `kind`.
fn smoothed_of(report: &LotReport, kind: LotKind) -> Vec<&naves_core::lot::Assessed> {
    report
        .assessed
        .iter()
        .filter(|lot| lot.area.kind == kind && matches!(lot.outcome, Outcome::Smoothed { .. }))
        .collect()
}

/// `LOT_RELIEF <kind> before <p95> <max> after <p95> <max>` per kind with smoothed lots, in metres.
fn lot_relief_lines(report: &LotReport) -> Vec<String> {
    let mut lines = Vec::new();
    for kind in LotKind::ALL {
        let lots = smoothed_of(report, kind);
        let mut before: Vec<f64> = lots.iter().map(|lot| lot.relief_before_m).collect();
        let mut after: Vec<f64> = lots.iter().map(|lot| lot.relief_after_m).collect();
        if before.iter().all(|value| !value.is_finite()) {
            continue;
        }
        let largest = |values: &[f64]| values.iter().copied().fold(0.0, f64::max);
        let (max_before, max_after) = (largest(&before), largest(&after));
        lines.push(format!(
            "LOT_RELIEF {} before {:.2} {max_before:.2} after {:.2} {max_after:.2}",
            kind.id(),
            percentile95(&mut before),
            percentile95(&mut after)
        ));
    }
    lines
}

/// `LOT_MOVE <kind> <p95 of the 95th-percentile moves> <largest move>` per kind with smoothed lots, in metres.
fn lot_move_lines(report: &LotReport) -> Vec<String> {
    let mut lines = Vec::new();
    for kind in LotKind::ALL {
        let lots = smoothed_of(report, kind);
        let mut moves: Vec<f64> = lots.iter().map(|lot| lot.move_p95_m).collect();
        if moves.iter().all(|value| !value.is_finite()) {
            continue;
        }
        let largest = lots.iter().map(|lot| lot.move_max_m).fold(0.0, f64::max);
        lines.push(format!(
            "LOT_MOVE {} {:.2} {largest:.2}",
            kind.id(),
            percentile95(&mut moves)
        ));
    }
    lines
}

/// `LOT_FLAG <id> <x> <y> steep|move_limited <value>` for every steep and every move-limited lot, at its centre.
fn lot_flag_lines(report: &LotReport) -> Vec<String> {
    let mut lines = Vec::new();
    for lot in &report.assessed {
        let at = centre(&lot.area);
        if lot.steep && matches!(lot.outcome, Outcome::Smoothed { .. }) {
            lines.push(format!(
                "LOT_FLAG {} {:.1} {:.1} steep {:.3}",
                lot.area.id, at.0, at.1, lot.slope_p95
            ));
        }
        if let Some(lambda) = report.move_limited(lot) {
            lines.push(format!(
                "LOT_FLAG {} {:.1} {:.1} move_limited {lambda:.3}",
                lot.area.id, at.0, at.1
            ));
        }
    }
    lines
}

/// `LOT_ENTRY <stretch> <step m>`.
fn lot_entry_line(stretch: &str, step: f64) -> String {
    format!("LOT_ENTRY {stretch} {step:.2}")
}

/// `LOT_THROUGH <stretch> <largest difference m>`.
fn lot_through_line(stretch: &str, largest: f64) -> String {
    format!("LOT_THROUGH {stretch} {largest:.2}")
}

/// `LOT_NEAR <rule> <count>`: how many findings of every rule lie within [`NEAR_LOT_M`] of a smoothed lot.
fn lot_near_lines(
    report: &LotReport,
    violations: &[naves_core::validate::Violation],
) -> Vec<String> {
    let smoothed: Vec<&LotArea> = report
        .assessed
        .iter()
        .filter(|lot| matches!(lot.outcome, Outcome::Smoothed { .. }))
        .map(|lot| &lot.area)
        .collect();
    let near = |at: (f64, f64)| {
        smoothed
            .iter()
            .any(|area| contains(area, at) || edge_distance(area, at) <= NEAR_LOT_M)
    };
    Rule::ALL
        .iter()
        .filter_map(|rule| {
            let count = violations
                .iter()
                .filter(|violation| violation.rule == *rule && near(violation.at))
                .count();
            (count > 0).then(|| format!("LOT_NEAR {} {count}", rule.id()))
        })
        .collect()
}

/// The height of the road's profile at `at`, interpolated between the two joints of the segment it lies on, over
/// the strips that own one of the roads for which `owns` is true.
fn profile_height_at(
    profiles: &naves_core::profile::Profiles,
    owns: &dyn Fn(usize) -> bool,
    at: (f64, f64),
) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for strip in &profiles.strips {
        if !strip.slots.iter().any(|&road| owns(road)) {
            continue;
        }
        for pair in strip.joints.windows(2) {
            let [from, to] = pair else { continue };
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 {
                (((at.0 - from.0) * dx + (at.1 - from.1) * dy) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (at.0 - from.0 - t * dx).hypot(at.1 - from.1 - t * dy);
            if best.is_none_or(|(_, nearest)| distance < nearest) {
                best = Some((from.2 + t * (to.2 - from.2), distance));
            }
        }
    }
    best.map(|(height, _)| height)
}

/// The step at a cut access road's entry: the built road's height at the end joint the entry junction holds (the
/// joint the `End` rule puts on the junction; the profile's height, not the height the hold asks for) against the
/// lot's target at that same joint. Where the chain holds no end to the junction, the road's profile is interpolated
/// at the junction's position and compared there.
fn entry_step(
    net: &naves_core::roadplace::PlacedNetwork,
    profiles: &naves_core::profile::Profiles,
    junctions: &Junctions,
    base: &Heightmap,
    report: &LotReport,
    entry: &CutAccess,
) -> Option<f64> {
    let surface = report
        .surfaces
        .iter()
        .find(|surface| surface.members.contains(&entry.lot))?;
    let (index, junction) = junctions.points.iter().enumerate().find(|(_, junction)| {
        junction.kind == naves_core::junctions::JunctionKind::LotEntry
            && junction.stretches.contains(&entry.stretch)
    })?;
    let owns = |road: usize| {
        net.roads
            .get(road)
            .is_some_and(|road| road.slot.stretch.split('|').any(|p| p == entry.stretch))
    };
    // the joint the entry junction holds as the end of the road: the road's end that reaches into the lot
    let held = net
        .chains
        .iter()
        .filter(|chain| chain.iter().any(|&road| owns(road)))
        .find_map(|chain| {
            chain_holds(net, chain, f64::from(base.cell_m), junctions, base)
                .into_iter()
                .find_map(|(_, hold)| {
                    hold.filter(|hold| hold.rule == HoldRule::End && hold.junction == index)
                })
        });
    let (at, height) = match held {
        // the road's own height at that joint, not the height the hold asks for: the two differ where the solve or
        // the strip stops honouring the hold, and that is what the figure has to show
        Some(hold) => (hold.at, profile_height_at(profiles, &owns, hold.at)?),
        // no joint of the chain is held to the junction: the road's profile at the junction's position
        None => (
            junction.at,
            profile_height_at(profiles, &owns, junction.at)?,
        ),
    };
    let ground = f64::from(base.sample(at.0, at.1).height);
    let target = surface.target(at, ground);
    (height.is_finite() && target.is_finite()).then(|| (height - target).abs())
}

/// The largest difference between a joint of the through `stretch` over a lot and the lot's surface there.
fn through_gap(
    net: &naves_core::roadplace::PlacedNetwork,
    profiles: &naves_core::profile::Profiles,
    base: &Heightmap,
    report: &LotReport,
    stretch: &str,
) -> Option<f64> {
    let owns = |road: usize| {
        net.roads
            .get(road)
            .is_some_and(|road| road.slot.stretch.split('|').any(|p| p == stretch))
    };
    let mut largest: Option<f64> = None;
    for strip in &profiles.strips {
        for (index, joint) in strip.joints.iter().enumerate() {
            // a joint belongs to the segments on both of its sides
            let of_stretch = [index.checked_sub(1), Some(index)]
                .into_iter()
                .flatten()
                .any(|segment| strip.slots.get(segment).is_some_and(|&road| owns(road)));
            if !of_stretch {
                continue;
            }
            let at = (joint.0, joint.1);
            for surface in &report.surfaces {
                if !surface.contains(at) {
                    continue;
                }
                let ground = f64::from(base.sample(at.0, at.1).height);
                let target = surface.target(at, ground);
                if target.is_finite() && joint.2.is_finite() {
                    let difference = (joint.2 - target).abs();
                    largest = Some(largest.map_or(difference, |best: f64| best.max(difference)));
                }
                break;
            }
        }
    }
    largest
}

#[cfg(test)]
mod tests {
    //! The lines the example prints about the lots: the formatting, not the run on a map.
    use super::*;
    use naves_core::junctions::{Junction, JunctionKind};
    use naves_core::lot::{Assessed, Form, LotSurface, NO_GROUP, Placement, Surface};
    use naves_core::netclean::{CutAccess, DroppedInLot};
    use naves_core::roadfit::Pose;
    use naves_core::roadplace::{PlacedNetwork, PlacedRoad, Slot};
    use naves_core::surface::SurfaceClass;
    use naves_core::validate::Violation;

    #[test]
    fn a_stage_switch_is_on_off_or_the_build_s_own() {
        let water = |value| switch_from("NAVES_WATER", value, false);
        assert_eq!(water(None), Ok(false));
        assert_eq!(water(Some("on")), Ok(true));
        assert_eq!(water(Some("off")), Ok(false));
        assert_eq!(switch_from("NAVES_RAIL", None, true), Ok(true));
        for other in ["", "1", "yes", "ON"] {
            assert_eq!(
                water(Some(other)),
                Err(format!("NAVES_WATER must be on or off, not {other:?}"))
            );
        }
    }

    fn area(id: &str, kind: LotKind) -> LotArea {
        LotArea {
            id: id.to_string(),
            kind,
            placement: Placement::Ground,
            outer: vec![
                (100.0, 100.0),
                (200.0, 100.0),
                (200.0, 200.0),
                (100.0, 200.0),
                (100.0, 100.0),
            ],
            holes: Vec::new(),
            area_m2: 10_000.0,
            surface_tag: None,
            holes_dropped: 0,
        }
    }

    fn smoothed(id: &str, kind: LotKind, form: Form, move_max_m: f64) -> Assessed {
        Assessed {
            area: area(id, kind),
            group: 0,
            outcome: Outcome::Smoothed { form },
            steep: false,
            move_p95_m: move_max_m / 2.0,
            move_max_m,
            slope_p95: 0.1,
            relief_before_m: 0.4,
            relief_after_m: 0.1,
            range_before: (100.0, 101.0),
            range_after: (100.2, 101.0),
            water_share: 0.0,
        }
    }

    fn unsmoothed(id: &str, kind: LotKind, outcome: Outcome) -> Assessed {
        Assessed {
            area: area(id, kind),
            group: NO_GROUP,
            outcome,
            steep: false,
            move_p95_m: f64::NAN,
            move_max_m: f64::NAN,
            slope_p95: f64::NAN,
            relief_before_m: f64::NAN,
            relief_after_m: f64::NAN,
            range_before: (f64::NAN, f64::NAN),
            range_after: (f64::NAN, f64::NAN),
            water_share: 0.0,
        }
    }

    fn surface(lambda: f64) -> LotSurface {
        LotSurface {
            group: 0,
            members: vec!["osm/way/1".to_string()],
            polygons: vec![(area("osm/way/1", LotKind::CarPark).outer, Vec::new())],
            surface: Surface {
                at: (150.0, 150.0),
                coeffs: [100.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                form: Form::Plane,
                lambda,
            },
        }
    }

    fn report(assessed: Vec<Assessed>, lambda: f64) -> LotReport {
        let classes = assessed
            .iter()
            .filter(|lot| !matches!(lot.outcome, Outcome::Excluded { .. }))
            .map(|lot| (lot.area.id.clone(), SurfaceClass::Tarmac))
            .collect::<Vec<_>>();
        let sources = vec![naves_core::lot::SurfaceSource::Tag; classes.len()];
        LotReport {
            assessed,
            surfaces: vec![surface(lambda)],
            classes,
            sources,
        }
    }

    #[test]
    fn the_outcome_lines_name_the_form_or_the_reason() {
        let report = report(
            vec![
                smoothed("osm/way/1", LotKind::CarPark, Form::Plane, 1.0),
                smoothed("osm/way/2", LotKind::CarPark, Form::Quadratic, 1.0),
                smoothed("osm/way/3", LotKind::CampSite, Form::Quadratic, 1.0),
                unsmoothed(
                    "osm/way/4",
                    LotKind::CarPark,
                    Outcome::SurfaceOnly {
                        reason: "street_side",
                    },
                ),
                unsmoothed(
                    "osm/way/5",
                    LotKind::CaravanSite,
                    Outcome::Excluded { reason: "in_water" },
                ),
            ],
            1.0,
        );
        assert_eq!(
            lot_outcome_lines(&report),
            [
                "LOT_OUTCOME car_park smoothed plane 1",
                "LOT_OUTCOME car_park smoothed quadratic 1",
                "LOT_OUTCOME car_park surface_only street_side 1",
                "LOT_OUTCOME camp_site smoothed quadratic 1",
                "LOT_OUTCOME caravan_site excluded in_water 1",
            ]
        );
    }

    #[test]
    fn the_roads_line_has_the_metres_and_the_counts() {
        let clean = CleanReport {
            lot_roads: vec![
                DroppedInLot {
                    stretch: "1:1-2".to_string(),
                    lot: "osm/way/1".to_string(),
                    length_m: 300.0,
                    at: (1.0, 2.0),
                },
                DroppedInLot {
                    stretch: "2:2-3".to_string(),
                    lot: "osm/way/1".to_string(),
                    length_m: 236.4,
                    at: (3.0, 4.0),
                },
            ],
            lot_access: vec![CutAccess {
                stretch: "3:3-4".to_string(),
                lot: "osm/way/1".to_string(),
                cut_m: 4.0,
                entry: (5.0, 6.0),
                node: 99,
            }],
            junctions_in_lots: 4,
            ..CleanReport::default()
        };
        assert_eq!(
            lot_roads_line(&clean),
            "LOT_ROADS removed 2 536 m, access cut 1, junctions removed 4"
        );
    }

    #[test]
    fn the_relief_and_move_lines_are_per_kind_and_by_the_nearest_rank() {
        let mut first = smoothed("osm/way/1", LotKind::CarPark, Form::Plane, 4.0);
        first.relief_before_m = 1.0;
        first.relief_after_m = 0.1;
        first.move_p95_m = 1.0;
        first.move_max_m = 2.0;
        let mut second = smoothed("osm/way/2", LotKind::CarPark, Form::Plane, 4.0);
        second.relief_before_m = 0.5;
        second.relief_after_m = 0.12;
        second.move_p95_m = 0.25;
        second.move_max_m = 1.0;
        let report = report(vec![first, second], 1.0);
        // nearest rank over two values is the larger one
        assert_eq!(
            lot_relief_lines(&report),
            ["LOT_RELIEF car_park before 1.00 1.00 after 0.12 0.12"]
        );
        assert_eq!(lot_move_lines(&report), ["LOT_MOVE car_park 1.00 2.00"]);
    }

    #[test]
    fn the_flags_name_the_lot_the_place_and_the_value() {
        let mut steep = smoothed("osm/way/1", LotKind::CarPark, Form::Plane, 1.0);
        steep.steep = true;
        steep.slope_p95 = 0.33;
        let report = report(vec![steep], 0.67);
        assert_eq!(
            lot_flag_lines(&report),
            [
                "LOT_FLAG osm/way/1 150.0 150.0 steep 0.330",
                "LOT_FLAG osm/way/1 150.0 150.0 move_limited 0.670",
            ]
        );
    }

    #[test]
    fn the_entry_and_through_lines_are_rounded_to_centimetres() {
        assert_eq!(lot_entry_line("1:1-2", 0.0), "LOT_ENTRY 1:1-2 0.00");
        assert_eq!(lot_entry_line("1:1-2", 0.284), "LOT_ENTRY 1:1-2 0.28");
        assert_eq!(lot_through_line("2:2-3", 0.31), "LOT_THROUGH 2:2-3 0.31");
    }

    /// A City road of the `stretch` from `a` to `b`.
    fn placed_road(
        stretch: &str,
        index: u32,
        kind: PlacedKind,
        a: (f64, f64),
        b: (f64, f64),
    ) -> PlacedRoad {
        let heading = (b.0 - a.0).atan2(b.1 - a.1);
        let pose = |p: (f64, f64)| Pose {
            x: p.0,
            y: p.1,
            heading,
        };
        PlacedRoad {
            slot: Slot {
                stretch: stretch.to_string(),
                index,
            },
            kind,
            family: naves_core::catalog::Family::City,
            drivable: true,
            model: "m".to_string(),
            origin: pose(a),
            start: pose(a),
            end: pose(b),
            width: 6.0,
            scale: 1.0,
            abreast: 1,
        }
    }

    fn network(roads: Vec<PlacedRoad>) -> PlacedNetwork {
        let mut net = PlacedNetwork::default();
        net.chains.push((0..roads.len()).collect());
        net.roads = roads;
        net
    }

    /// The strip of a road of `joints` (x, y, z), one segment per pair of joints, in road order.
    fn profiles(joints: Vec<(f64, f64, f64)>) -> naves_core::profile::Profiles {
        naves_core::profile::Profiles {
            clearances: Vec::new(),
            banks: Vec::new(),
            strips: vec![RoadStrip {
                slots: (0..joints.len().saturating_sub(1)).collect(),
                joints,
                bridge: Vec::new(),
                junction: Vec::new(),
                side_slope: Vec::new(),
                half_width: 3.0,
                rank: 0,
            }],
            excesses: Vec::new(),
        }
    }

    /// The entry of the stretch `s` into the lot `osm/way/1`, whose surface is the plane (or quadratic)
    /// `coeffs` about `at`.
    fn entry_with(
        roads: Vec<PlacedRoad>,
        joints: Vec<(f64, f64, f64)>,
        at: (f64, f64),
        coeffs: [f64; 6],
        entry_at: (f64, f64),
    ) -> (PlacedNetwork, naves_core::profile::Profiles, Junctions) {
        let net = network(roads);
        let profiles = profiles(joints);
        let mut surface = surface(1.0);
        surface.surface.at = at;
        surface.surface.coeffs = coeffs;
        // the terrain is flat at 100 m everywhere
        let ground = 100.0;
        let height = surface.target(entry_at, ground);
        let (gx, gy) = surface.surface.gradient_at(entry_at);
        let mut junctions = Junctions::default();
        junctions.points.push(Junction {
            at: entry_at,
            kind: JunctionKind::LotEntry,
            ground,
            height,
            rank: 0,
            patch_m: 3.0,
            stretches: std::iter::once("s".to_string()).collect(),
            lower: std::collections::BTreeSet::new(),
            gradient: (gx, gy),
            tilt_axis: None,
            tilt_cap: 0.0,
            fixed: false,
        });
        junctions.lots.push(surface);
        (net, profiles, junctions)
    }

    /// The base of a flat terrain of 100 m, for the entries below.
    fn flat_base() -> Heightmap {
        Heightmap {
            size: 64,
            cell_m: 6.25,
            h: vec![100.0; 64 * 64],
        }
    }

    fn entry_report(coeffs: [f64; 6]) -> LotReport {
        let mut lot_report = report(
            vec![smoothed("osm/way/1", LotKind::CarPark, Form::Plane, 1.0)],
            1.0,
        );
        lot_report.surfaces[0].surface.at = (0.0, 10.0);
        lot_report.surfaces[0].surface.coeffs = coeffs;
        lot_report
    }

    fn entry(stretch: &str) -> CutAccess {
        CutAccess {
            stretch: stretch.to_string(),
            lot: "osm/way/1".to_string(),
            cut_m: 4.0,
            entry: (0.0, 10.0),
            node: 7,
        }
    }

    #[test]
    fn the_entry_step_is_measured_at_the_end_joint_the_junction_holds() {
        // the road descends from the entry junction at (0, 10) to the far end of its end cap at (0, 16.25), on a
        // lot whose surface climbs 50 %: the old measure compared the cap's end with the target at the junction
        // (3.125 m, the road's climb over the cap), not at the same point (0.000 m)
        let roads = vec![
            placed_road("s", 0, PlacedKind::Piece, (0.0, 0.0), (0.0, 10.0)),
            placed_road("s", 1, PlacedKind::EndCap, (0.0, 10.0), (0.0, 16.25)),
        ];
        let joints = vec![(0.0, 0.0, 100.0), (0.0, 10.0, 105.0), (0.0, 16.25, 108.125)];
        // the surface is the 50 % plane `105 + 0.5·(y − 10)`; with lambda 1 the target is the surface itself
        let (net, profiles, junctions) = entry_with(
            roads,
            joints,
            (0.0, 10.0),
            [105.0, 0.0, 0.5, 0.0, 0.0, 0.0],
            (0.0, 10.0),
        );
        let lot_report = entry_report([105.0, 0.0, 0.5, 0.0, 0.0, 0.0]);
        let step = entry_step(
            &net,
            &profiles,
            &junctions,
            &flat_base(),
            &lot_report,
            &entry("s"),
        )
        .expect("an entry");
        assert!(step.abs() < 1e-9, "{step}");
    }

    #[test]
    fn the_entry_step_reports_the_residual_at_the_end_joint_not_the_climb() {
        // the same road and lot, whose surface curves by `0.008·(y − 10)²`: the joint on the cap's end is held to
        // the junction's plane (108.125 m), the lot's surface there is 108.4375 m, so the step is 0.3125 m, not the
        // 3.125 m from the junction's target to the cap's end
        let roads = vec![
            placed_road("s", 0, PlacedKind::Piece, (0.0, 0.0), (0.0, 10.0)),
            placed_road("s", 1, PlacedKind::EndCap, (0.0, 10.0), (0.0, 16.25)),
        ];
        let joints = vec![(0.0, 0.0, 100.0), (0.0, 10.0, 105.0), (0.0, 16.25, 108.125)];
        let coeffs = [105.0, 0.0, 0.5, 0.0, 0.0, 0.008];
        let (net, profiles, junctions) =
            entry_with(roads, joints, (0.0, 10.0), coeffs, (0.0, 10.0));
        let lot_report = entry_report(coeffs);
        let step = entry_step(
            &net,
            &profiles,
            &junctions,
            &flat_base(),
            &lot_report,
            &entry("s"),
        )
        .expect("an entry");
        assert!((step - 0.3125).abs() < 1e-9, "{step}");
    }

    #[test]
    fn the_entry_step_reads_the_built_road_not_the_height_the_hold_asks_for() {
        // the same road and lot as above, but the strip's joint on the cap's end is at 108.000 m: the road stops
        // 0.125 m below the 108.125 m the entry's plane asks for there, and the step has to show that 0.125 m
        let roads = vec![
            placed_road("s", 0, PlacedKind::Piece, (0.0, 0.0), (0.0, 10.0)),
            placed_road("s", 1, PlacedKind::EndCap, (0.0, 10.0), (0.0, 16.25)),
        ];
        let joints = vec![(0.0, 0.0, 100.0), (0.0, 10.0, 105.0), (0.0, 16.25, 108.0)];
        let coeffs = [105.0, 0.0, 0.5, 0.0, 0.0, 0.0];
        let (net, profiles, junctions) =
            entry_with(roads, joints, (0.0, 10.0), coeffs, (0.0, 10.0));
        let lot_report = entry_report(coeffs);
        let step = entry_step(
            &net,
            &profiles,
            &junctions,
            &flat_base(),
            &lot_report,
            &entry("s"),
        )
        .expect("an entry");
        assert!((step - 0.125).abs() < 1e-9, "{step}");
    }

    #[test]
    fn an_entry_no_joint_of_which_is_held_is_measured_at_the_junctions_position() {
        // a 40 m road whose end joints are 20 m from the entry junction: no joint lies in the junction's patch and
        // none is near enough for an end hold, so the profile is interpolated at the junction: 110 m there against
        // the lot's target of 109 m
        let roads = vec![placed_road(
            "s",
            0,
            PlacedKind::Piece,
            (0.0, 0.0),
            (0.0, 40.0),
        )];
        let joints = vec![(0.0, 0.0, 100.0), (0.0, 40.0, 120.0)];
        let coeffs = [104.0, 0.0, 0.5, 0.0, 0.0, 0.0];
        let (net, profiles, junctions) =
            entry_with(roads, joints, (0.0, 10.0), coeffs, (0.0, 20.0));
        let lot_report = entry_report(coeffs);
        let step = entry_step(
            &net,
            &profiles,
            &junctions,
            &flat_base(),
            &lot_report,
            &entry("s"),
        )
        .expect("an entry");
        assert!((step - 1.0).abs() < 1e-9, "{step}");
    }

    #[test]
    fn the_near_lines_count_only_the_findings_within_fifty_metres_of_a_smoothed_lot() {
        let report = report(
            vec![
                smoothed("osm/way/1", LotKind::CarPark, Form::Plane, 1.0),
                unsmoothed(
                    "osm/way/2",
                    LotKind::CampSite,
                    Outcome::SurfaceOnly {
                        reason: "no_vertex",
                    },
                ),
            ],
            1.0,
        );
        let violation = |rule, at| Violation {
            rule,
            at,
            message: String::new(),
        };
        let violations = vec![
            violation(Rule::RoadGap, (150.0, 150.0)),
            violation(Rule::RoadGap, (240.0, 150.0)),
            violation(Rule::RoadGap, (1000.0, 1000.0)),
            violation(Rule::LotSteep, (900.0, 900.0)),
        ];
        assert_eq!(
            lot_near_lines(&report, &violations),
            ["LOT_NEAR road_gap 2"]
        );
    }

    /// The strip of the joints (0, 0), (40, 0), (40, 40): 80 m of road in two segments, no bridge.
    fn corner_strip() -> RoadStrip {
        let mut profiles = profiles(vec![
            (0.0, 0.0, 100.0),
            (40.0, 0.0, 100.0),
            (40.0, 40.0, 100.0),
        ]);
        profiles.strips.remove(0)
    }

    #[test]
    fn the_stations_of_a_run_keep_the_step_and_follow_the_joints() {
        let strip = corner_strip();
        let runs = strip_runs(&strip);
        assert_eq!(runs, [vec![0, 1]]);
        let stations = run_stations(&strip, &runs[0], 10.0);
        // 0 m to 80 m in steps of 10 m, the end of the run included
        assert_eq!(stations.len(), 9);
        for station in &stations[1..] {
            assert!((station.3 - 10.0).abs() < 1e-9, "{}", station.3);
        }
        let at = |station: &Station| station.0;
        // the start, the corner (taken as the end of the first segment), then along the second one
        assert_eq!(at(&stations[0]), (0.0, 0.0));
        assert!((at(&stations[4]).0 - 40.0).abs() < 1e-9 && at(&stations[4]).1.abs() < 1e-9);
        assert!(
            (at(&stations[5]).0 - 40.0).abs() < 1e-9 && (at(&stations[5]).1 - 10.0).abs() < 1e-9
        );
        assert!(
            (at(&stations[8]).0 - 40.0).abs() < 1e-9 && (at(&stations[8]).1 - 40.0).abs() < 1e-9
        );
        // the direction of the segment the station lies on, for the fall across the road
        assert!((stations[4].1.0 - 1.0).abs() < 1e-9 && stations[4].1.1.abs() < 1e-9);
        assert!(stations[5].1.0.abs() < 1e-9 && (stations[5].1.1 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_bridge_deck_splits_the_run_and_is_never_sampled() {
        let mut strip = corner_strip();
        // the second segment is a deck: the samples stop at the corner and start again beyond it
        strip.bridge = vec![false, true];
        assert_eq!(strip_runs(&strip), [vec![0]]);
        let stations = run_stations(&strip, &[0], 10.0);
        assert_eq!(stations.len(), 5);
        // every one of them lies on the first segment, none on the deck
        assert!(stations.iter().all(|station| station.0.1.abs() < 1e-9));
    }

    /// A railway (index 0) and a road (index 1) with one exception at (100, 0) and a clearance table that has one run in it
    /// and one 300 m along that nothing explains.
    fn summary_fixture() -> (
        naves_export::generate::RailReport,
        naves_export::corridor_stage::CorridorReport,
        Vec<Violation>,
    ) {
        use naves_core::corridor::{Cause, Exception, Kind, Run};
        use naves_export::generate::{ClearanceRun, OnRoadSite, RailReport};
        let run = |at: (f64, f64), length_m: f64| ClearanceRun {
            stretch: "100:1-2".to_owned(),
            road: "101:3-4".to_owned(),
            at,
            distance_m: 3.0,
            shortfall_m: 3.0,
            length_m,
            summed_m2: 3.0 * length_m,
            // the report of this fixture carries no rails: a run is the one piece it was measured as
            from_m: 0.0,
            to_m: length_m,
        };
        let rail = RailReport {
            clearance_after: vec![run((102.0, 0.0), 25.0), run((400.0, 0.0), 60.0)],
            on_road: vec![
                OnRoadSite {
                    stretch: "100:1-2".to_owned(),
                    road: "101:3-4".to_owned(),
                    at: (102.0, 0.0),
                    pieces: 3,
                    metres: 30.0,
                    left_out: 1,
                    cause: Some((Cause::Crossing, "crossing".to_owned())),
                    carried: true,
                    open_m: 0.0,
                },
                OnRoadSite {
                    stretch: "100:1-2".to_owned(),
                    road: "101:3-4".to_owned(),
                    at: (400.0, 0.0),
                    pieces: 2,
                    metres: 10.0,
                    left_out: 0,
                    cause: None,
                    carried: false,
                    open_m: 10.0,
                },
            ],
            ..RailReport::default()
        };
        let corridor = naves_export::corridor_stage::CorridorReport {
            ids: vec![
                (Kind::Rail, "100:1-2".to_owned()),
                (Kind::Road, "101:3-4".to_owned()),
            ],
            exceptions: vec![Exception {
                run: Run {
                    a: 0,
                    b: 1,
                    at: (100.0, 0.0),
                    length_m: 25.0,
                    from_m: 75.0,
                    to_m: 100.0,
                    gap_m: -1.0,
                    short_m: 3.0,
                    summed_m2: 75.0,
                },
                cause: Cause::Crossing,
                held_by: "crossing".to_owned(),
                from_at: (75.0, 0.0),
                to_at: (100.0, 0.0),
            }],
            ..naves_export::corridor_stage::CorridorReport::default()
        };
        let violation = |rule| Violation {
            rule,
            at: (0.0, 0.0),
            message: String::new(),
        };
        let violations = vec![
            violation(Rule::CorridorException),
            violation(Rule::RoadRailConflict),
            violation(Rule::RoadRailConflict),
            violation(Rule::RailPieceOnRoad),
        ];
        (rail, corridor, violations)
    }

    #[test]
    fn the_summary_counts_in_all_and_without_the_exceptions() {
        let (rail, corridor, violations) = summary_fixture();
        let lines = summary_lines(&rail, Some(&corridor), &violations);
        let has = |text: &str| lines.iter().any(|l| l == text);
        assert!(
            has("SUMMARY clearance_after all runs 2 short_m 85 short_m2 255.0"),
            "{lines:#?}"
        );
        assert!(
            has("SUMMARY clearance_after without_exceptions runs 1 short_m 60 short_m2 180.0"),
            "{lines:#?}"
        );
        assert!(
            has("SUMMARY road_rail_conflict all 3 without_exceptions 2"),
            "{lines:#?}"
        );
        assert!(
            has(
                "SUMMARY rail_piece_on_road all 2 pieces 5 left_out 1 metres 40 without_exceptions 1 metres 10"
            ),
            "{lines:#?}"
        );
        assert!(has("SUMMARY corridor_exception 1"), "{lines:#?}");
    }

    #[test]
    fn nothing_left_without_an_exception_prints_zero_and_not_minus_zero() {
        let (mut rail, corridor, violations) = summary_fixture();
        // every run is explained, every site is carried
        rail.clearance_after.truncate(1);
        rail.on_road.truncate(1);
        let lines = summary_lines(&rail, Some(&corridor), &violations);
        let has = |text: &str| lines.iter().any(|l| l == text);
        assert!(
            has("SUMMARY clearance_after without_exceptions runs 0 short_m 0 short_m2 0.0"),
            "{lines:#?}"
        );
        assert!(
            has(
                "SUMMARY rail_piece_on_road all 1 pieces 3 left_out 1 metres 30 without_exceptions 0 metres 0"
            ),
            "{lines:#?}"
        );
        assert!(lines.iter().all(|l| !l.contains("-0")), "{lines:#?}");
    }

    #[test]
    fn a_site_whose_exception_no_finding_carries_is_counted_without_exceptions() {
        let (mut rail, corridor, violations) = summary_fixture();
        // the step explains the site, but no clearance run reaches its exception: the build tells it as `rail_piece_on_road`
        rail.on_road[0].carried = false;
        rail.on_road[0].open_m = 30.0;
        let lines = summary_lines(&rail, Some(&corridor), &violations);
        assert!(
            lines.iter().any(|l| l
                == "SUMMARY rail_piece_on_road all 2 pieces 5 left_out 1 metres 40 without_exceptions 2 metres 40"),
            "{lines:#?}"
        );
    }

    #[test]
    fn an_exception_line_has_its_pair_place_cause_and_the_track_on_the_road() {
        let (rail, corridor, mut violations) = summary_fixture();
        // another run's finding at the very same place comes first and is not this run's
        let mut other = violations[0].clone();
        other.at = (102.0, 0.0);
        other.message = "railway stretch 999:1-2 and road 101:3-4 are short".to_owned();
        violations.insert(0, other);
        violations[1].at = (102.0, 0.0);
        violations[1].message = "railway stretch 100:1-2 and road 101:3-4: the finding".to_owned();
        let lines = exception_lines(&rail, &corridor, &violations);
        assert_eq!(lines.len(), 1, "{lines:#?}");
        let line = &lines[0];
        for part in [
            "EXCEPTION railway stretch 100:1-2 road 101:3-4",
            "at (102.0, 0.0)",
            "over 25 m",
            "cause Crossing",
            "held_by crossing",
            "on_road 3 pieces 30 m",
            "| railway stretch 100:1-2 and road 101:3-4: the finding",
        ] {
            assert!(line.contains(part), "{part:?} missing in {line}");
        }
    }

    #[test]
    fn the_breakdown_counts_the_road_rail_runs_by_class() {
        use naves_core::corridor::{Cause, Kind, Run, RunClass};
        let run = |at: (f64, f64), length_m: f64| Run {
            a: 0,
            b: 1,
            at,
            length_m,
            from_m: 0.0,
            to_m: length_m,
            gap_m: 1.0,
            short_m: 2.0,
            summed_m2: 2.0 * length_m,
        };
        let report = naves_export::corridor_stage::CorridorReport {
            ids: vec![
                (Kind::Road, "101:3-4".to_owned()),
                (Kind::Rail, "100:1-2".to_owned()),
            ],
            after: vec![
                run((1.0, 0.0), 10.0),
                run((2.0, 0.0), 30.0),
                run((3.0, 0.0), 5.0),
            ],
            classes: vec![
                RunClass::Held(Cause::Bridge),
                RunClass::TightArcNearby,
                RunClass::Held(Cause::Bridge),
            ],
            ..naves_export::corridor_stage::CorridorReport::default()
        };
        let lines = breakdown_lines(&report);
        assert!(
            lines
                .iter()
                .any(|l| l == "BREAKDOWN class held_bridge runs 2 short_m 15"),
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l == "BREAKDOWN class tight_arc_nearby_upper_bound runs 1 short_m 30"),
            "{lines:#?}"
        );
        assert!(
            lines.iter().any(|l| l == "BREAKDOWN all runs 3 short_m 45"),
            "{lines:#?}"
        );
    }
}

/// `NAVES_RAIL_FIT=1`: only the rail fit, in seconds: the rail ways of the project's OpenStreetMap data as stretches, widened
/// (unless `NAVES_RAIL_WIDEN=off`) and fitted line by line with the catalog of the game, a `FIT` line for each stretch.
fn rail_fit_probe(dir: &Path, project: &Project, tools: &Tools) {
    use naves_core::catalog::Family;
    let frame = MapGeo::new(project).expect("frame");
    let data = project_data(dir, project).expect("osm").expect("osm data");
    let window = frame.window(100.0).expect("window");
    let ways = naves_core::osm::rail_ways_from(&data, window);
    let features = naves_core::features::rail_features(&ways, &frame, project.map_size_m());
    let rails = naves_core::roadnet::split_rails(&naves_core::roadnet::build_graph(&features)).1;
    let catalog = road_catalog(tools, &tools.cache_dir).expect("catalog");
    let trackbed: BTreeSet<i64> = features
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                naves_core::features::FeatureKind::Rail {
                    trackbed_only: true,
                    ..
                }
            )
        })
        .map(|f| f.way_id)
        .collect();
    let skip = |s: &naves_core::roadnet::Stretch| {
        s.tunnel
            || naves_core::roadnet::stretch_ways(&s.id)
                .iter()
                .any(|w| trackbed.contains(w))
    };
    let (stretches, lines, r) = if std::env::var("NAVES_RAIL_WIDEN").as_deref() == Ok("off") {
        let lines =
            naves_core::roadplace::place_rail_lines(&catalog, &rails.stretches, &|_| false, &skip);
        (
            rails.stretches.clone(),
            lines,
            naves_core::railwiden::RailWidenReport::default(),
        )
    } else {
        naves_core::railwiden::place_widened_rails(
            &catalog,
            &rails.stretches,
            &|_| false,
            &skip,
            &skip,
            &BTreeSet::new(),
            &[],
        )
    };
    println!(
        "FIT widened {} unreached {} max_move {:.2}",
        r.curves, r.unreached, r.max_move_m
    );
    if let Ok(id) = std::env::var("NAVES_RAIL_TRY") {
        for s in rails.stretches.iter().filter(|s| s.id == id) {
            let min = naves_core::railwiden::min_rail_radius(&catalog, s.family).unwrap();
            for hold in [(false, false), (true, true), (false, true)] {
                for inward_ok in [false, true] {
                    for m in [0.96, 1.0, 1.15] {
                        let o = naves_core::smooth::WidenOptions {
                            hold_start_heading: hold.0,
                            hold_end_heading: hold.1,
                            inward_ok,
                        };
                        let w = naves_core::smooth::widen_line(&s.points, min * m, &|_| false, o);
                        println!(
                            "TRY hold {hold:?} inward {inward_ok} m {m}: {:?}",
                            w.map(|w| (w.zones, w.reached, w.max_move_m))
                        );
                    }
                }
            }
        }
    }
    if let Ok(id) = std::env::var("NAVES_RAIL_DUMP") {
        for (before, after) in rails.stretches.iter().zip(&stretches) {
            if before.id == id {
                for (name, s) in [("orig", before), ("wide", after)] {
                    for p in &s.points {
                        println!("DUMP {name} {:.3} {:.3}", p.0, p.1);
                    }
                }
            }
        }
    }
    let (mut pieces, mut km, mut gaps, mut out) = (0usize, 0.0, 0usize, 0usize);
    for line in &lines {
        if let Some(p) = &line.plain_switch {
            println!(
                "PLAIN {} node {} at {:?}: {}",
                line.stretch, p.node, p.at, p.reason
            );
        }
        let len: f64 = stretches
            .iter()
            .find(|s| s.id == line.stretch)
            .map_or(0.0, |s| {
                s.points
                    .windows(2)
                    .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                    .sum()
            });
        match &line.outcome {
            Ok(p) => {
                pieces += p.pieces.len();
                km += len / 1000.0;
                let miss = !p.closed;
                gaps += usize::from(miss && line.ends_line);
                println!(
                    "FIT {} len {len:.1} set {:?} pieces {} gap {:.3} dev {:.2} ends_line {} closed {}",
                    line.stretch,
                    p.set == Family::RailSmall,
                    p.pieces.len(),
                    p.gap_m,
                    p.max_deviation_m,
                    line.ends_line,
                    p.closed
                );
            }
            Err(e) => {
                out += 1;
                println!("FIT {} len {len:.1} LEFT OUT {}", line.stretch, e.reason);
            }
        }
    }
    println!(
        "FIT total track_km {km:.3} pieces {pieces} per_km {:.1} line_end_misses {gaps} left_out {out}",
        pieces as f64 / km.max(1e-9)
    );
}

/// The corridor step of the build (spec 4.1, 5.2, 5.5) as its own report has it: a `CORRIDOR before` line per run it found
/// and the metres of line and the room short of by the pair of kinds, a `CORRIDOR moved` line per moved member, a
/// `CORRIDOR after` line per run that is left and the sums again, and how often the lines of two kinds cross.
///
/// The runs, the moves and what is left after the step are the build's own (`CorridorReport`, the section `corridor` of
/// `build/report.json`): the analysis reads them, it does not measure the members a second time with other inputs. A run is
/// measured along one of its two members (the one with the lower index); to give the metres spec 9 counts, the step puts the
/// members in the order `rail`, `road`, `water`, so a pair with a track gives metres of track and a road beside a waterway
/// metres of road.
///
/// Only the crossings are counted here, on the members the graph and the OpenStreetMap lines give (the lines of the copy, not
/// the widened ones a build fits): the count is of the lines that cross, which the ground and the lots' holds do not change.
fn corridor_report(prefix: &str, report: Option<&naves_export::corridor_stage::CorridorReport>) {
    use naves_core::corridor::Kind;
    // the names and kinds a run names, by the index the step reports: its members, then the obstacles
    let ids = report.map(|report| &report.ids);
    let name = |i: usize| -> (String, &'static str) {
        ids.and_then(|ids| ids.get(i)).map_or_else(
            || (format!("{i}"), "obstacle"),
            |(kind, id)| {
                (
                    id.clone(),
                    naves_export::corridor_stage::kind_name_of(*kind),
                )
            },
        )
    };
    let kind_of = |i: usize| -> Kind {
        ids.and_then(|ids| ids.get(i))
            .map_or(Kind::Water, |(kind, _)| *kind)
    };
    // the room short of by the pair of kinds, in square metres: a lake counts as water
    let bucket = |a: Kind, b: Kind| -> Option<usize> {
        match (a, b) {
            (Kind::Road, Kind::Rail) | (Kind::Rail, Kind::Road) => Some(0),
            (Kind::Road, Kind::Water) | (Kind::Water, Kind::Road) => Some(1),
            (Kind::Rail, Kind::Water) | (Kind::Water, Kind::Rail) => Some(2),
            _ => None,
        }
    };
    // the metres of line short and the room short of it, by the pair of kinds: a lake counts as water
    let sums = |runs: &[naves_core::corridor::Run]| -> ([f64; 3], [f64; 3]) {
        let (mut metres, mut squared) = ([0.0_f64; 3], [0.0_f64; 3]);
        for run in runs {
            if let Some(k) = bucket(kind_of(run.a), kind_of(run.b)) {
                metres[k] += run.length_m;
                squared[k] += run.summed_m2;
            }
        }
        (metres, squared)
    };
    // a build with no group has no report and no runs: the zero sums say so in the same shape as the rest
    let before = report.map_or(&[][..], |report| &report.before[..]);
    let after = report.map_or(&[][..], |report| &report.after[..]);
    for run in before {
        let (ida, kinda) = name(run.a);
        let (idb, kindb) = name(run.b);
        println!(
            "{prefix} before {kinda} {ida} {kindb} {idb} at ({:.0}, {:.0}) gap {:.1} short {:.1} over {:.0}",
            run.at.0, run.at.1, run.gap_m, run.short_m, run.length_m
        );
    }
    let (metres, squared) = sums(before);
    println!(
        "{prefix} short_m road_rail {:.0} road_water {:.0} rail_water {:.0}",
        metres[0], metres[1], metres[2]
    );
    println!(
        "{prefix} short_m2 road_rail {:.1} road_water {:.1} rail_water {:.1}",
        squared[0], squared[1], squared[2]
    );
    for moved in report.map_or(&[][..], |report| &report.moved[..]) {
        println!(
            "{prefix} moved {} {} furthest {:.1} sideways {:.1} over {:.0}",
            naves_export::corridor_stage::kind_name_of(moved.kind),
            moved.id,
            moved.furthest_m,
            moved.sideways_m,
            moved.length_m
        );
    }
    for run in after {
        let (ida, kinda) = name(run.a);
        let (idb, kindb) = name(run.b);
        println!(
            "{prefix} after {kinda} {ida} {kindb} {idb} at ({:.0}, {:.0}) gap {:.1} short {:.1} over {:.0}",
            run.at.0, run.at.1, run.gap_m, run.short_m, run.length_m
        );
    }
    let (metres, squared) = sums(after);
    println!(
        "{prefix} after_short_m road_rail {:.0} road_water {:.0} rail_water {:.0}",
        metres[0], metres[1], metres[2]
    );
    println!(
        "{prefix} after_short_m2 road_rail {:.1} road_water {:.1} rail_water {:.1}",
        squared[0], squared[1], squared[2]
    );
    if let Some(report) = report {
        pass2_lines(prefix, &report.pass2);
        let held = report
            .crossing_sites
            .iter()
            .filter(|site| site.held)
            .count();
        let reverted = report.crossing_sites.len() - held;
        println!(
            "{prefix} CROSSINGS changed {} held {held} reverted {reverted} end_on {} true {}",
            report.crossing_sites.len(),
            report
                .crossing_sites
                .iter()
                .filter(|site| site.end_on)
                .count(),
            report
                .crossing_sites
                .iter()
                .filter(|site| !site.end_on)
                .count(),
        );
        for site in &report.crossing_sites {
            println!(
                "{prefix} CROSSING {:?} round {} {} {} at ({:.1}, {:.1}) before {} after {} {} {}",
                site.pass,
                site.round,
                site.members.0,
                site.members.1,
                site.at.0,
                site.at.1,
                site.crossings.0,
                site.crossings.1,
                if site.end_on { "end_on" } else { "true" },
                if site.held { "held" } else { "reverted" },
            );
        }
    }
}

/// The `WATERRUN` lines: what a road or a railway still lacks to the room of a water (with the water stage on), each
/// part with the class of the water (`Lake` for an area) and the cause that holds it, `none` for a
/// `road_water_conflict` or `rail_water_conflict`; then the `WATERSUM` totals by line kind, water class and cause.
fn water_run_lines(
    dir: &Path,
    project: &Project,
    report: &naves_export::corridor_stage::CorridorReport,
) -> Vec<String> {
    use naves_core::corridor::Kind;
    use naves_core::features::FeatureKind;
    // the class of each waterway way, read as the build reads it
    let mut classes: BTreeMap<i64, String> = BTreeMap::new();
    if let (Ok(frame), Ok(Some(data))) = (MapGeo::new(project), project_data(dir, project))
        && let Ok(window) = frame.window(0.0)
    {
        let ways = naves_core::osm::water_ways_from(&data, window);
        let nodes = naves_core::osm::water_nodes_from(&data, window);
        let areas = naves_core::water::water_areas(&data, &frame);
        for f in naves_core::features::water_features(
            &ways,
            &nodes,
            &areas,
            &frame,
            project.map_size_m(),
        ) {
            if let FeatureKind::Waterway { class, .. } = f.kind {
                classes.insert(f.way_id, format!("{class:?}"));
            }
        }
    }
    let exceptions = report
        .exceptions
        .iter()
        .map(|e| (&e.run, format!("{:?}", e.cause), e.held_by.as_str()));
    let open = report
        .unexplained_water
        .iter()
        .map(|run| (run, "none".to_owned(), "-"));
    let mut sums: BTreeMap<(String, String, String), (usize, f64)> = BTreeMap::new();
    let mut lines = Vec::new();
    for (run, cause, held_by) in exceptions.chain(open) {
        let (Some(a), Some(b)) = (report.ids.get(run.a), report.ids.get(run.b)) else {
            continue;
        };
        let (line, water) = match (a.0, b.0) {
            (Kind::Road | Kind::Rail, Kind::Water) => (a, b),
            (Kind::Water, Kind::Road | Kind::Rail) => (b, a),
            _ => continue,
        };
        let way = water
            .1
            .split('#')
            .next()
            .and_then(|w| w.parse::<i64>().ok());
        let class = way
            .filter(|_| water.1.contains('#'))
            .and_then(|way| classes.get(&way).cloned())
            .unwrap_or_else(|| "Lake".to_owned());
        let kind = naves_export::corridor_stage::kind_name_of(line.0);
        let entry = sums
            .entry((kind.to_owned(), class.clone(), cause.clone()))
            .or_default();
        entry.0 += 1;
        entry.1 += run.length_m;
        lines.push(format!(
            "WATERRUN {kind} {} water {} {class} at ({:.0}, {:.0}) over {:.0} short {:.1} cause {cause} held_by {held_by}",
            line.1, water.1, run.at.0, run.at.1, run.length_m, run.short_m
        ));
    }
    for ((kind, class, cause), (n, m)) in sums {
        lines.push(format!(
            "WATERSUM {kind} {class} {cause} runs {n} short_m {m:.1}"
        ));
    }
    lines
}

/// What the second pass did with each group of the step (`CorridorReport::pass2`): the counts of the groups that qualified by
/// their outcome, then one line for every group that qualified, with what it lacked before and after each attempt.
fn pass2_lines(prefix: &str, groups: &[naves_export::corridor_stage::Pass2Group]) {
    use naves_export::corridor_stage::{Pass2Outcome, Pass2Result, Pass2Skip};
    let count = |wanted: Pass2Outcome| groups.iter().filter(|g| g.outcome() == wanted).count();
    let qualified = groups
        .iter()
        .filter(|g| g.outcome() != Pass2Outcome::Skipped)
        .count();
    println!(
        "{prefix} pass2 groups {qualified} kept {} refused_break {} refused_no_gain {} changed_crossing {} retry_kept {} failed {}",
        count(Pass2Outcome::Kept),
        count(Pass2Outcome::RefusedBreak),
        count(Pass2Outcome::RefusedNoGain),
        count(Pass2Outcome::ChangedCrossing),
        count(Pass2Outcome::RetryKept),
        count(Pass2Outcome::Failed),
    );
    let skipped = |why: Pass2Skip| groups.iter().filter(|g| g.skipped == Some(why)).count();
    println!(
        "{prefix} pass2 total {} skipped no_solution {} reverted {} no_rail {} enough {}",
        groups.len(),
        skipped(Pass2Skip::NoSolution),
        skipped(Pass2Skip::Reverted),
        skipped(Pass2Skip::NoRail),
        skipped(Pass2Skip::Enough),
    );
    for group in groups {
        let outcome = group.outcome();
        if outcome == Pass2Outcome::Skipped {
            continue;
        }
        println!(
            "{prefix} pass2 group {:?} rails {} members {} m2_before {:.1} subs {}",
            outcome,
            group.rails.join("+"),
            group.members,
            group.short_m2.unwrap_or(f64::NAN),
            group.subs.len()
        );
        for sub in &group.subs {
            let attempts: Vec<String> = sub
                .attempts
                .iter()
                .map(|attempt| match &attempt.result {
                    Pass2Result::Kept(m2) => format!("{} kept {m2:.1}", attempt.params),
                    Pass2Result::Broken(ids, m2) => {
                        format!("{} break {} m2 {m2:.1}", attempt.params, ids.join("+"))
                    }
                    Pass2Result::NoGain(m2) => format!("{} no_gain m2 {m2:.1}", attempt.params),
                    Pass2Result::Crossing(reverted) => {
                        format!(
                            "{} reverted ({:.1}, {:.1}) {} {}",
                            attempt.params,
                            reverted.at.0,
                            reverted.at.1,
                            reverted.members.0,
                            reverted.members.1
                        )
                    }
                    Pass2Result::NoMove => format!("{} no_move", attempt.params),
                    Pass2Result::SolveFailed => format!("{} solve_failed", attempt.params),
                })
                .collect();
            println!(
                "{prefix} pass2 sub rails {} members {} unknowns {} m2_before {:.1} attempts [{}]",
                sub.rails.join("+"),
                sub.members,
                sub.unknowns,
                sub.before_m2,
                attempts.join("; ")
            );
        }
    }
}

fn corridor_runs(
    report: Option<&naves_export::corridor_stage::CorridorReport>,
    graph: &naves_core::roadnet::RoadGraph,
    rails: &naves_core::roadnet::Rails,
    placed: Option<&naves_core::roadnet::Rails>,
    bed_ways: &std::collections::BTreeSet<i64>,
    bridge_water: &[naves_core::features::WaterLine],
    catalog: &PieceCatalog,
) {
    use naves_core::corridor::{Kind, crossings};
    let t = Instant::now();
    corridor_report("CORRIDOR", report);
    // the lines of two kinds that cross, on the members the graph and the OpenStreetMap lines give
    let water = bridge_water.to_vec();
    let count = |rails: &naves_core::roadnet::Rails| -> ([usize; 3], Vec<String>) {
        let members =
            naves_export::corridor_stage::members(graph, rails, &water, catalog, &|_| 1, false);
        let bucket = |a: Kind, b: Kind| -> Option<usize> {
            match (a, b) {
                (Kind::Road, Kind::Rail) | (Kind::Rail, Kind::Road) => Some(0),
                (Kind::Road, Kind::Water) | (Kind::Water, Kind::Road) => Some(1),
                (Kind::Rail, Kind::Water) | (Kind::Water, Kind::Rail) => Some(2),
                _ => None,
            }
        };
        let kind_at = |i: usize| -> Kind { members.get(i).map_or(Kind::Water, |m| m.kind) };
        let mut counted = [0_usize; 3];
        let mut pairs = Vec::new();
        for ((a, b), n) in crossings(&members) {
            if let Some(k) = bucket(kind_at(a), kind_at(b)) {
                counted[k] += n;
                if k == 0
                    && let (Some(x), Some(y)) = (members.get(a), members.get(b))
                {
                    let at = x.line.first().copied().unwrap_or_default();
                    pairs.push(format!(
                        "{} {} {n} at ({:.0}, {:.0}) places {}",
                        x.id,
                        y.id,
                        at.0,
                        at.1,
                        crossing_places(&x.line, &y.line)
                    ));
                }
            }
        }
        (counted, pairs)
    };
    let (counted, _) = count(rails);
    println!(
        "CORRIDOR crossings road_rail {} road_water {} rail_water {}",
        counted[0], counted[1], counted[2]
    );
    // the drawn lines, track and trackbed apart (the trackbeds by the way of their stretch's id, as the build knows them)
    let is_bed = |s: &naves_core::roadnet::Stretch| {
        s.id.split(':')
            .next()
            .and_then(|w| w.parse::<i64>().ok())
            .is_some_and(|w| bed_ways.contains(&w))
    };
    {
        let part = |bed: bool| -> naves_core::roadnet::Rails {
            let mut rails = rails.clone();
            rails.stretches.retain(|s| is_bed(s) == bed);
            for stretch in &mut rails.stretches {
                stretch.path = false;
            }
            rails
        };
        let (track, track_pairs) = count(&part(false));
        let (bed, bed_pairs) = count(&part(true));
        for pair in &track_pairs {
            println!("CORRIDOR crossing_drawn track {pair}");
        }
        for pair in &bed_pairs {
            println!("CORRIDOR crossing_drawn trackbed {pair}");
        }
        println!(
            "CORRIDOR crossings_drawn road_track {} road_trackbed {} (rail_water: track {}, trackbed {})",
            track[0], bed[0], track[2], bed[2]
        );
    }
    // the same against the railways as placed (the lines the fit chose), where the build has them: a road that the step moved off
    // a widened curve can cross a drawn line that it does not cross as placed
    // (the abandoned trackbeds are `path` stretches, which `members` skips: they are counted apart, with the flag cleared, on their
    // placed line, which is the drawn one)
    if let Some(placed) = placed {
        let part = |bed: bool| -> naves_core::roadnet::Rails {
            let mut rails = placed.clone();
            rails.stretches.retain(|s| s.path == bed);
            for stretch in &mut rails.stretches {
                stretch.path = false;
            }
            rails
        };
        let (track, track_pairs) = count(&part(false));
        let (bed, bed_pairs) = count(&part(true));
        for pair in &track_pairs {
            println!("CORRIDOR crossing_placed track {pair}");
        }
        for pair in &bed_pairs {
            println!("CORRIDOR crossing_placed trackbed {pair}");
        }
        println!(
            "CORRIDOR crossings_placed road_track {} road_trackbed {} (rail_water: track {}, trackbed {})",
            track[0], bed[0], track[2], bed[2]
        );
    }
    println!("TIMING corridor {:.1} s", t.elapsed().as_secs_f64());
}

/// Where the lines `a` and `b` cross, as `corridor::crossings` counts them: each pass-through away from the ends of both
/// lines, and each end of one line that lies within `END_CONTACT_M` of the other (not near an end of it), marked `end`. For the
/// pair lines, so that a crossing can be found on the map (the pair's own `at` is the first point of its first line).
///
/// This re-implements the contact rule of the core's `crossings_of` (with `ends_on` and `near_an_end`,
/// `crates/naves-core/src/corridor/measure.rs`), which is private there. The two must agree: the number of places printed
/// for a pair must equal its count. Change both together.
fn crossing_places(a: &[(f64, f64)], b: &[(f64, f64)]) -> String {
    use naves_core::corridor::END_CONTACT_M;
    let dist = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1);
    let near_an_end = |line: &[(f64, f64)], q: (f64, f64)| {
        line.first()
            .zip(line.last())
            .is_some_and(|(f, l)| dist(*f, q) <= END_CONTACT_M || dist(*l, q) <= END_CONTACT_M)
    };
    let to_line = |p: (f64, f64), line: &[(f64, f64)]| -> f64 {
        line.windows(2)
            .filter_map(|w| match w {
                [s, e] => {
                    let (dx, dy) = (e.0 - s.0, e.1 - s.1);
                    let len2 = dx * dx + dy * dy;
                    let t = if len2 > 0.0 {
                        (((p.0 - s.0) * dx + (p.1 - s.1) * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    Some(dist(p, (s.0 + t * dx, s.1 + t * dy)))
                }
                _ => None,
            })
            .fold(f64::INFINITY, f64::min)
    };
    let mut places: Vec<String> = naves_core::roadnet::lines_cross_at(a, b)
        .into_iter()
        .filter(|q| !(near_an_end(a, *q) || near_an_end(b, *q)))
        .map(|q| format!("({:.1}, {:.1})", q.0, q.1))
        .collect();
    for (line, other) in [(a, b), (b, a)] {
        let mut ends: Vec<(f64, f64)> = line.first().copied().into_iter().collect();
        if let (Some(f), Some(l)) = (line.first(), line.last())
            && dist(*f, *l) > END_CONTACT_M
        {
            ends.push(*l);
        }
        for end in ends {
            if to_line(end, other) <= END_CONTACT_M && !near_an_end(other, end) {
                places.push(format!("({:.1}, {:.1}) end", end.0, end.1));
            }
        }
    }
    places.join(" ")
}

/// The crossings of the build's final roads (`features`) with the railways as the build placed them (`placed`), for the track
/// and for the abandoned trackbeds apart: `members` skips a trackbed (`stretch.path`), so the trackbeds are counted with the flag
/// cleared. A trackbed is laid on its drawn line. `features` are the OpenStreetMap roads, not moved by the step, so this is the
/// count of the network without the step. Printed as `RAIL crossings_placed_unmoved_roads`.
fn placed_crossings(
    features: &[naves_core::features::Feature],
    placed: &naves_core::roadnet::Rails,
    tools: &Tools,
) {
    use naves_core::corridor::{Kind, crossings};
    let Ok(catalog) = road_catalog(tools, &tools.cache_dir) else {
        println!("RAIL crossings_placed unavailable (no catalog)");
        return;
    };
    let (roads, _) = naves_core::roadnet::split_rails(&naves_core::roadnet::build_graph(features));
    let count =
        |keep: &dyn Fn(&naves_core::roadnet::Stretch) -> bool| -> (usize, usize, Vec<String>) {
            let mut rails = placed.clone();
            rails.stretches.retain(|s| keep(s));
            for stretch in &mut rails.stretches {
                stretch.path = false;
            }
            let members =
                naves_export::corridor_stage::members(&roads, &rails, &[], &catalog, &|_| 1, false);
            let kind_at = |i: usize| members.get(i).map(|m| m.kind);
            let mut n = 0;
            let mut pairs = Vec::new();
            for ((a, b), k) in crossings(&members) {
                if matches!(
                    (kind_at(a), kind_at(b)),
                    (Some(Kind::Road), Some(Kind::Rail)) | (Some(Kind::Rail), Some(Kind::Road))
                ) {
                    n += k;
                    if let (Some(x), Some(y)) = (members.get(a), members.get(b)) {
                        let at = x.line.first().copied().unwrap_or_default();
                        pairs.push(format!(
                            "{} {} {k} at ({:.0}, {:.0}) places {}",
                            x.id,
                            y.id,
                            at.0,
                            at.1,
                            crossing_places(&x.line, &y.line)
                        ));
                    }
                }
            }
            (n, rails.stretches.len(), pairs)
        };
    let (track, tracks, track_pairs) = count(&|s| !s.path);
    let (bed, beds, bed_pairs) = count(&|s| s.path);
    for pair in &track_pairs {
        println!("RAIL crossing_placed_unmoved_roads track {pair}");
    }
    for pair in &bed_pairs {
        println!("RAIL crossing_placed_unmoved_roads trackbed {pair}");
    }
    println!(
        "RAIL crossings_placed_unmoved_roads road_track {track} ({tracks} stretches) road_trackbed {bed} ({beds} stretches)"
    );
}

/// One number of the final heights, of every object with its place, height and tilt along and across, of the ground and of
/// every finding and warning: two runs with the same number built the same map and told the same about it.
fn build_digest(generated: &naves_export::generate::Generated) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::hash::DefaultHasher::new();
    for height in generated.heightmap.h.iter().chain(&generated.heights) {
        hasher.write_u32(height.to_bits());
    }
    hasher.write(format!("{:?}", generated.objects).as_bytes());
    for tilt in generated.pitches.iter().chain(&generated.rolls) {
        hasher.write_u64(tilt.to_bits());
    }
    hasher.write(format!("{:?}", generated.surfaces).as_bytes());
    hasher.write(format!("{:?}", generated.violations).as_bytes());
    hasher.write(format!("{:?}", generated.warnings).as_bytes());
    hasher.finish()
}

/// `NAVES_RAIL`: the build's pipeline with the rail stage `on` or `off`, and its `BUILD` and `RAIL` blocks.
fn rail_measure(dir: &Path, project: &mut Project, tools: &Tools, grid: bool) {
    use naves_core::catalog::Family;
    use naves_core::roadfit::FitRules;
    let rail = switch("NAVES_RAIL", Stages::DEFAULT.rail);
    let water = switch("NAVES_WATER", Stages::DEFAULT.water);
    if grid {
        project.roads.height_solve = naves_core::project::HeightSolve::Grid;
    }
    let stages = Stages {
        rail,
        water,
        corridor: std::env::var("NAVES_CORRIDOR").ok().as_deref() != Some("off")
            && Stages::DEFAULT.corridor,
        lots: LOTS_ENABLED,
        vegetation: switch("NAVES_VEGETATION", Stages::DEFAULT.vegetation),
        power: switch("NAVES_POWER", Stages::DEFAULT.power),
        ..Stages::DEFAULT
    };
    let t = Instant::now();
    let (generated, timings) = naves_export::timing::with_timings(|| {
        naves_export::generate::generate_with(dir, project, tools, stages, &|step| {
            eprintln!("  [{:7.1} s] {step}", t.elapsed().as_secs_f64());
        })
    });
    let generated = generated.expect("build");
    println!(
        "BUILD rail={rail} water={water} solve={} wall {:.1} s",
        if grid { "grid" } else { "joints" },
        t.elapsed().as_secs_f64()
    );
    println!("BUILD stats {:?}", generated.stats);
    let mut by_rule: BTreeMap<&str, usize> = BTreeMap::new();
    for v in &generated.violations {
        *by_rule.entry(v.rule.id()).or_default() += 1;
    }
    for (rule, n) in &by_rule {
        println!("BUILD finding {rule} {n}");
    }
    println!("BUILD objects {}", generated.objects.len());
    println!("BUILD digest {:016x}", build_digest(&generated));
    match &generated.water_report {
        Some(report) => {
            println!("WATER spans {}", report.spans);
            for line in report.log_lines() {
                println!("{line}");
            }
        }
        None => println!("WATER none (water={water})"),
    }
    // the corridor step of this build, as its own report has it
    corridor_report("BUILD CORRIDOR", generated.corridor.as_ref());
    if let Some(corridor) = generated.corridor.as_ref().filter(|_| water) {
        for line in water_run_lines(dir, project, corridor) {
            println!("{line}");
        }
    }
    // every finding of the build with its place, to compare two runs site by site
    if std::env::var_os("NAVES_FINDINGS").is_some() {
        for v in &generated.violations {
            println!(
                "FINDING {} {:.1} {:.1} {}",
                v.rule.id(),
                v.at.0,
                v.at.1,
                v.message
            );
        }
        println!(
            "OBJECTS vegetation {} wires {}",
            generated.vegetation.len(),
            generated.wires.len()
        );
    }
    // what OpenStreetMap has in the window, for comparison with the km the build carries
    if let (Ok(frame), Ok(Some(data))) = (MapGeo::new(project), project_data(dir, project))
        && let Ok(window) = frame.window(100.0)
    {
        {
            let ways = naves_core::osm::rail_ways_from(&data, window);
            let mut km: BTreeMap<String, f64> = BTreeMap::new();
            for feature in naves_core::features::rail_features(&ways, &frame, project.map_size_m())
            {
                if let naves_core::features::FeatureKind::Rail {
                    set,
                    trackbed_only,
                    bridge,
                    tunnel,
                    ..
                } = feature.kind
                {
                    let length: f64 = feature
                        .points
                        .windows(2)
                        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                        .sum();
                    // the tightest bend of the line: the circle through three vertices at least 8 m apart
                    let mut tight = f64::INFINITY;
                    let mut at = (0.0, 0.0);
                    let mut kept: Vec<(f64, f64)> = Vec::new();
                    for p in &feature.points {
                        if kept
                            .last()
                            .is_none_or(|q| (p.0 - q.0).hypot(p.1 - q.1) >= 8.0)
                        {
                            kept.push(*p);
                        }
                    }
                    for w in kept.windows(3) {
                        let (a, b, c) = (w[0], w[1], w[2]);
                        let cross = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                        let (ab, bc, ca) = (
                            (b.0 - a.0).hypot(b.1 - a.1),
                            (c.0 - b.0).hypot(c.1 - b.1),
                            (a.0 - c.0).hypot(a.1 - c.1),
                        );
                        if cross.abs() > 1e-9 {
                            let radius = ab * bc * ca / (2.0 * cross.abs());
                            if radius < tight {
                                tight = radius;
                                at = b;
                            }
                        }
                    }
                    if tight.is_finite() && !trackbed_only {
                        println!(
                            "RAIL osm_line {} {set:?} {:.0} m tightest radius {tight:.0} m at ({:.0}, {:.0})",
                            feature.id, length, at.0, at.1
                        );
                    }
                    let key = format!(
                        "{set:?}{}{}{}",
                        if trackbed_only { " trackbed" } else { " track" },
                        if bridge { " bridge" } else { "" },
                        if tunnel { " tunnel" } else { "" }
                    );
                    *km.entry(key).or_default() += length / 1000.0;
                }
            }
            for (key, value) in km {
                println!("RAIL osm_km {key} {value:.3}");
            }
        }
    }
    let Some(report) = generated.rail.as_ref() else {
        println!("RAIL none (stage off or no railway to place)");
        return;
    };
    println!("RAIL track_km {:.3}", report.track_km);
    println!("RAIL track_m {:.2}", report.track_km * 1000.0);
    println!("RAIL trackbed_km {:.3}", report.trackbed_km);
    println!("RAIL pieces {}", report.pieces);
    placed_crossings(&generated.features, &report.rails, tools);
    println!("RAIL pieces_per_km {:.1}", report.pieces_per_km);
    println!(
        "RAIL widened_curves {} unreached {} max_move_m {:.2}",
        report.widened_curves, report.widen_unreached, report.widen_max_move_m
    );
    println!(
        "RAIL runs_before {} runs_after {}",
        report.clearance_before.len(),
        report.clearance_after.len()
    );
    for (label, runs) in [
        ("before", &report.clearance_before),
        ("after", &report.clearance_after),
    ] {
        for run in runs {
            println!(
                "RAIL clearance_{label} {} road {} at ({:.0}, {:.0}) edge distance {:.1} m short {:.1} m over {:.0} m",
                run.stretch,
                run.road,
                run.at.0,
                run.at.1,
                run.distance_m,
                run.shortfall_m,
                run.length_m
            );
        }
    }
    println!("RAIL max_grade {:.4}", report.max_grade);
    println!("RAIL max_grade_change {:.4}", report.max_grade_change);
    println!("RAIL bed_cut_m3 {:.0}", report.cut_m3);
    println!("RAIL bed_fill_m3 {:.0}", report.fill_m3);
    // the solved height of every piece of track, by the stretch it is on (plan Task 16, fix round 1): the track's height
    // never follows a road, so two runs of the build that differ in a road rule must print the same lines here
    let mut track_heights: BTreeMap<&str, (usize, f64, f64)> = BTreeMap::new();
    for (object, height) in generated.objects.iter().zip(&generated.heights) {
        let Some(id) = object.id.as_ref().filter(|id| id.preset == "rail") else {
            continue;
        };
        let entry = track_heights
            .entry(id.feature.as_str())
            .or_insert((0, 0.0, 0.0));
        entry.0 += 1;
        entry.1 += f64::from(*height);
        entry.2 += f64::from(*height).abs();
    }
    for (stretch, (pieces, sum, abs)) in &track_heights {
        println!("RAIL heights {stretch} pieces {pieces} sum {sum:.6} abs {abs:.6}");
    }
    println!(
        "RAIL crossings level {} (with block {}) separated {}",
        report.crossings.level, report.crossings.level_blocks, report.crossings.separated
    );
    println!("RAIL bridges {}", report.bridges);
    // the road bridge of way 788287708 beside crossing A (R62): where its part ends against the nearest crossing block
    r62_bridge_fit(&generated, 788_287_708);
    println!("RAIL signals {}", report.signals);
    println!("RAIL platforms {}", report.platforms);
    // the ends of the platforms made (two for each), for the table of the stations
    for o in generated
        .objects
        .iter()
        .filter(|o| o.model == naves_core::rail::PLATFORM_START_MODEL)
    {
        println!(
            "RAIL platform_end {} at ({:.1}, {:.1})",
            o.id.as_ref().map_or("", |id| id.feature.as_str()),
            o.x,
            o.y
        );
    }
    println!("RAIL sets {:?}", report.sets);
    let count = |needle: &str| {
        generated
            .objects
            .iter()
            .filter(|o| {
                o.model
                    .to_ascii_lowercase()
                    .contains(&needle.to_ascii_lowercase())
            })
            .count()
    };
    println!("RAIL turnouts {}", count("TurnOut"));
    println!("RAIL buffer_stops {}", count("LineBreak"));
    if let Ok(catalog) = road_catalog(tools, &tools.cache_dir) {
        for family in [Family::Rail, Family::RailSmall] {
            for piece in catalog.rail(family) {
                if piece.part == naves_core::catalog::rail::RailPart::Arc {
                    println!(
                        "RAIL arc {family:?} {} length {:.2} m angle {:.1} deg",
                        piece.model, piece.length_m, piece.angle_deg
                    );
                }
            }
            println!(
                "RAIL fit_rules {family:?} {:?}",
                FitRules::for_family(&catalog, family)
            );
        }
    }
    let by_stretch: Vec<String> = report
        .stretch_sets
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    println!("RAIL stretch_sets {}", by_stretch.join(" "));
    let mut rail_rules: BTreeMap<&str, Vec<&naves_core::validate::Violation>> = BTreeMap::new();
    for v in &generated.violations {
        let id = v.rule.id();
        if id.starts_with("rail") || id == "road_rail_conflict" || id == "corridor_exception" {
            rail_rules.entry(id).or_default().push(v);
        }
    }
    for (rule, list) in &rail_rules {
        println!("RAIL finding {rule} count {}", list.len());
        for v in list.iter().take(40) {
            println!(
                "RAIL   worst {rule} at ({:.1}, {:.1}) {}",
                v.at.0, v.at.1, v.message
            );
        }
    }
    // the sites of every road rule, one stable line each: `SITE <rule> <x> <y> <message>`. The counts of a run hide which
    // site moved; two runs are compared by these lines (plan Task 16, part B3a). The message names the ids
    for v in &generated.violations {
        let id = v.rule.id();
        if matches!(
            id,
            "road_misses_terrain"
                | "road_conflict"
                | "road_not_drivable"
                | "path_too_steep"
                | "bridge_buried"
                | "earthworks_capped"
                | "join_without_junction"
                | "road_gap"
                | "road_grade"
                | "road_in_water"
                | "bridge_deck_far_from_ground"
                | "bridge_clearance_implausible"
        ) {
            // the stretches of the placed objects within 8 m of the site (and the way ids in its message), each with how far
            // the corridor step moved its way
            let mut ways: BTreeMap<String, f64> = BTreeMap::new();
            let mut stretches: Vec<&str> = generated
                .objects
                .iter()
                .filter(|o| (o.x - v.at.0).hypot(o.y - v.at.1) <= 8.0)
                .filter_map(|o| o.id.as_ref().map(|i| i.feature.as_str()))
                .collect();
            stretches.extend(
                v.message
                    .split(|c: char| !(c.is_ascii_digit() || c == ':' || c == '-'))
                    .filter(|t| t.contains(':') && t.starts_with(|c: char| c.is_ascii_digit())),
            );
            for stretch in stretches {
                let way = stretch.split(':').next().unwrap_or("");
                let moved = {
                    generated.corridor.as_ref().map_or(0.0, |c| {
                        c.moved
                            .iter()
                            .filter(|m| m.id.split(':').next() == Some(way))
                            .map(|m| m.furthest_m)
                            .fold(0.0, f64::max)
                    })
                };
                let entry = ways.entry(way.to_string()).or_insert(0.0);
                *entry = entry.max(moved);
            }
            let ways: Vec<String> = ways.iter().map(|(w, m)| format!("{w}:{m:.1}")).collect();
            println!(
                "SITE {id} {:.2} {:.2} ways=[{}] {}",
                v.at.0,
                v.at.1,
                ways.join(","),
                v.message
            );
        }
    }
    // the double print of the corridor's result, the exceptions and drops in detail, and why the runs are still short
    for line in summary_lines(report, generated.corridor.as_ref(), &generated.violations) {
        println!("{line}");
    }
    if let Some(corridor) = generated.corridor.as_ref() {
        for line in exception_lines(report, corridor, &generated.violations)
            .into_iter()
            .chain(dropped_lines(corridor))
            .chain(breakdown_lines(corridor))
        {
            println!("{line}");
        }
    }
    // every run of pieces of track on a road, with the cause the step names for it where it names one
    for site in &report.on_road {
        println!(
            "ONROAD stretch {} road {} at ({:.1}, {:.1}) pieces {} left_out {} metres {:.0} cause {}",
            site.stretch,
            site.road,
            site.at.0,
            site.at.1,
            site.pieces,
            site.left_out,
            site.metres,
            site.cause.as_ref().map_or_else(
                || "none".to_owned(),
                |(cause, by)| format!("{cause:?} {by}")
            )
        );
    }
    // one line for each piece of a run the build tells apart (plan Task 16, fix round 1): the parts a cause holds and the
    // parts it does not, with their own length and place
    for run in &report.clearance_after {
        let Some(corridor) = generated.corridor.as_ref() else {
            println!(
                "SHORT run {} road {} at ({:.0}, {:.0}) over {:.0} m exception none",
                run.stretch, run.road, run.at.0, run.at.1, run.length_m
            );
            continue;
        };
        for piece in pieces_of(run, corridor, report) {
            let explained = match &piece.cause {
                naves_export::generate::PieceCause::None => "none".to_owned(),
                naves_export::generate::PieceCause::Platform(own) => format!("Platform {own}"),
                naves_export::generate::PieceCause::Part { exception, .. } => {
                    format!("{:?} {}", exception.cause, exception.held_by)
                }
            };
            println!(
                "SHORT run {} road {} at ({:.0}, {:.0}) over {:.0} m exception {}",
                run.stretch, run.road, piece.at.0, piece.at.1, piece.length_m, explained
            );
        }
    }
    let table = timings.table();
    if !table.is_empty() {
        println!("{table}");
    }
    let (asked, made, stored) = generated.fit_memo;
    println!("FITMEMO asked {asked} made {made} stored {stored}");
    // the widenings of the corridor step: how often a fit asked for one and how often the step had already made it
    let (widen_calls, widen_hits) = generated
        .corridor
        .as_ref()
        .map_or((0, 0), |report| report.widen_memo);
    println!("WIDEN calls {widen_calls} hits {widen_hits}");
}

/// The pieces of a clearance run, cut with the parts of the corridor step's causes exactly as the build cuts them (plan
/// Task 16, fix round 1): the parts a cause holds, each of its own length and place, and the parts it does not.
fn pieces_of<'a>(
    run: &naves_export::generate::ClearanceRun,
    corridor: &'a naves_export::corridor_stage::CorridorReport,
    rail: &naves_export::generate::RailReport,
) -> Vec<naves_export::generate::ClearancePiece<'a>> {
    naves_export::generate::cut_clearance_run(run, corridor, &rail.rails)
}

/// The `SUMMARY` lines of the corridor's result (plan Task 16, Step 3): what is short of its room and how many conflicts and
/// pieces of track on a road there are, printed twice — in all, and without the runs that are `corridor_exception`s, where the
/// maintainer's zero has to hold. The prefixes are fixed so that a script can diff two runs.
fn summary_lines(
    rail: &naves_export::generate::RailReport,
    corridor: Option<&naves_export::corridor_stage::CorridorReport>,
    violations: &[naves_core::validate::Violation],
) -> Vec<String> {
    // the run as the build tells it: the metres of it that no cause holds, and that share of what it lacks in all (plan
    // Task 16, fix round 1). Without a report a run is what it was measured as.
    let open_of = |run: &naves_export::generate::ClearanceRun| -> (f64, f64) {
        let Some(report) = corridor else {
            return (run.length_m, run.summed_m2);
        };
        let open = pieces_of(run, report, rail)
            .iter()
            .filter(|piece| matches!(piece.cause, naves_export::generate::PieceCause::None))
            .fold(0.0, |sum, piece| sum + piece.length_m);
        let share = if run.length_m > 0.0 {
            open / run.length_m
        } else {
            0.0
        };
        (open, run.summed_m2 * share)
    };
    let n = rail.clearance_after.len();
    let m = rail
        .clearance_after
        .iter()
        .fold(0.0, |sum, run| sum + run.length_m);
    let m2 = rail
        .clearance_after
        .iter()
        .fold(0.0, |sum, run| sum + run.summed_m2);
    let open_runs: Vec<(f64, f64)> = rail
        .clearance_after
        .iter()
        .map(&open_of)
        .filter(|(open, _)| *open > 1e-6)
        .collect();
    let nx = open_runs.len();
    let mx = open_runs.iter().fold(0.0, |sum, (open, _)| sum + open);
    let m2x = open_runs.iter().fold(0.0, |sum, (_, m2)| sum + m2);
    let count = |rule: Rule| violations.iter().filter(|v| v.rule == rule).count();
    let (conflicts, exceptions) = (
        count(Rule::RoadRailConflict),
        count(Rule::CorridorException),
    );
    let on_road_all = rail.on_road.len();
    // folds from 0.0: the sum of an empty f64 iterator is -0.0 and would print as `-0`
    let on_road_m = rail.on_road.iter().fold(0.0, |sum, site| sum + site.metres);
    // without the runs that a `corridor_exception` finding carries: the ones the build reports as `rail_piece_on_road`
    let open: Vec<_> = rail
        .on_road
        .iter()
        .filter(|site| site.open_m > 0.0)
        .collect();
    let open_m = open.iter().fold(0.0, |sum, site| sum + site.open_m);
    vec![
        format!("SUMMARY clearance_after all runs {n} short_m {m:.0} short_m2 {m2:.1}"),
        format!(
            "SUMMARY clearance_after without_exceptions runs {nx} short_m {mx:.0} short_m2 {m2x:.1}"
        ),
        format!(
            "SUMMARY road_rail_conflict all {} without_exceptions {conflicts}",
            conflicts + exceptions
        ),
        format!(
            "SUMMARY rail_piece_on_road all {on_road_all} pieces {} left_out {} metres {on_road_m:.0} without_exceptions {} metres {open_m:.0}",
            rail.on_road.iter().map(|site| site.pieces).sum::<usize>(),
            rail.on_road.iter().map(|site| site.left_out).sum::<usize>(),
            open.len()
        ),
        format!("SUMMARY corridor_exception {exceptions}"),
        format!(
            "SUMMARY corridor_road_dropped {}",
            count(Rule::CorridorRoadDropped)
        ),
        format!("SUMMARY corridor_in_water {}", count(Rule::CorridorInWater)),
        format!("SUMMARY corridor_knot {}", count(Rule::CorridorKnot)),
        format!(
            "SUMMARY corridor_earthwork_large {}",
            count(Rule::CorridorEarthworkLarge)
        ),
    ]
}

/// The `EXCEPTION` lines: one for each `corridor_exception` finding (a run of the placed track that the step explains), with its
/// pair, place, length, cause, what holds it and the track that stands on the road there, then the finding's message in words.
fn exception_lines(
    rail: &naves_export::generate::RailReport,
    corridor: &naves_export::corridor_stage::CorridorReport,
    violations: &[naves_core::validate::Violation],
) -> Vec<String> {
    // one line for each piece of a run that a cause holds (plan Task 16, fix round 1): a run whose crossing is held over
    // 20 m of it is one 20 m exception, and the rest of it is a `road_rail_conflict`, not an exception
    let mut out = Vec::new();
    for run in &rail.clearance_after {
        for piece in pieces_of(run, corridor, rail) {
            // a platform that is not placed is no exception of the corridor's list: the runs of the tracks around it are
            // the platform's, with the platform's own stretch as what holds them (plan Task 16)
            let (cause, held_by) = match &piece.cause {
                naves_export::generate::PieceCause::None => continue,
                naves_export::generate::PieceCause::Platform(own) => {
                    (naves_core::corridor::Cause::Platform, own.clone())
                }
                naves_export::generate::PieceCause::Part { exception, .. } => {
                    (exception.cause, exception.held_by.clone())
                }
            };
            // the pieces of track on a road that this part of the exception explains
            let (pieces, metres) = rail
                .on_road
                .iter()
                .filter(|site| match &piece.cause {
                    naves_export::generate::PieceCause::Part { exception, .. } => corridor
                        .explains(&site.stretch, &site.road, site.at, site.metres)
                        .is_some_and(|found| std::ptr::eq(found, *exception)),
                    _ => false,
                })
                .fold((0, 0.0), |(p, m), site| (p + site.pieces, m + site.metres));
            let message = violations
                .iter()
                .find(|v| {
                    v.rule == Rule::CorridorException
                        && v.at == piece.at
                        && v.message.contains(&run.stretch)
                        && v.message.contains(&run.road)
                })
                .map_or("", |v| v.message.as_str());
            out.push(format!(
                "EXCEPTION railway stretch {} road {} at ({:.1}, {:.1}) over {:.0} m short {:.1} m cause {:?} held_by {} on_road {pieces} pieces {metres:.0} m | {message}",
                run.stretch,
                run.road,
                piece.at.0,
                piece.at.1,
                piece.length_m,
                run.shortfall_m,
                cause,
                held_by,
            ));
        }
    }
    out
}

/// The `DROPPED` lines: every road the step cut out of a bed, with where it lay.
fn dropped_lines(corridor: &naves_export::corridor_stage::CorridorReport) -> Vec<String> {
    corridor
        .dropped
        .iter()
        .map(|cut| {
            let at = corridor.place_of(&cut.id).unwrap_or_default();
            format!(
                "DROPPED road {} beside {} at ({:.1}, {:.1}) length {:.0} m from {:.0} m to {:.0} m",
                cut.id, cut.beside, at.0, at.1, cut.length_m, cut.from, cut.to
            )
        })
        .collect()
}

/// The `BREAKDOWN` lines (plan Task 11's breakdown, Task 16): the runs of road and track that the step leaves short, by the
/// class of the whole run ([`naves_core::corridor::RunClass`]), with the metres of each, then every run on a line of its own.
fn breakdown_lines(corridor: &naves_export::corridor_stage::CorridorReport) -> Vec<String> {
    use naves_core::corridor::Kind;
    let kind = |i: usize| corridor.ids.get(i).map(|(kind, _)| *kind);
    let id = |i: usize| {
        corridor
            .ids
            .get(i)
            .map_or("obstacle", |(_, id)| id.as_str())
    };
    let mut by_class: BTreeMap<String, (usize, f64)> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut all = (0_usize, 0.0_f64);
    for (run, class) in corridor.after.iter().zip(&corridor.classes) {
        let pair = (kind(run.a), kind(run.b));
        if !matches!(
            pair,
            (Some(Kind::Road), Some(Kind::Rail)) | (Some(Kind::Rail), Some(Kind::Road))
        ) {
            continue;
        }
        let entry = by_class.entry(class.name()).or_default();
        entry.0 += 1;
        entry.1 += run.length_m;
        all.0 += 1;
        all.1 += run.length_m;
        lines.push(format!(
            "BREAKDOWN run {} {} {} at ({:.0}, {:.0}) over {:.0} m short {:.1} m",
            class.name(),
            id(run.a),
            id(run.b),
            run.at.0,
            run.at.1,
            run.length_m,
            run.short_m
        ));
    }
    let mut out: Vec<String> = by_class
        .iter()
        .map(|(class, (n, m))| format!("BREAKDOWN class {class} runs {n} short_m {m:.0}"))
        .collect();
    out.push(format!("BREAKDOWN all runs {} short_m {:.0}", all.0, all.1));
    out.extend(lines);
    out
}

/// `RAIL r62_bridge` lines: for each road bridge whose stretches name the way `way`, its part (start along the bridge, length,
/// growth, fallbacks) and the distance from each end of the part to the nearest level crossing block (R62).
fn r62_bridge_fit(generated: &naves_export::generate::Generated, way: i64) {
    let point_along = |points: &[(f64, f64)], mut s: f64| -> Option<(f64, f64)> {
        for w in points.windows(2) {
            let length = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            if s <= length && length > 0.0 {
                let t = (s / length).max(0.0);
                return Some((
                    w[0].0 + t * (w[1].0 - w[0].0),
                    w[0].1 + t * (w[1].1 - w[0].1),
                ));
            }
            s -= length;
        }
        points.last().copied()
    };
    let blocks: Vec<(f64, f64)> = generated
        .objects
        .iter()
        .filter(|o| o.model.to_ascii_lowercase().contains("crossing_block"))
        .map(|o| (o.x, o.y))
        .collect();
    let nearest = |p: (f64, f64)| {
        blocks
            .iter()
            .map(|b| ((b.0 - p.0).hypot(b.1 - p.1), *b))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let mut any = false;
    for b in generated.bridges.iter().filter(|b| {
        b.stretches
            .iter()
            .any(|s| naves_core::roadnet::stretch_ways(s).contains(&way))
    }) {
        any = true;
        let fallback: Vec<String> = b.fallback.iter().map(ToString::to_string).collect();
        println!(
            "RAIL r62_bridge way {way} stretch {} part_start {:.2} part_length {:.2} grown ({:.2}, {:.2}) fallback {fallback:?}",
            b.stretch, b.part_start, b.part_length, b.grown.0, b.grown.1
        );
        let line = generated
            .features
            .iter()
            .find(|f| f.way_id == way)
            .map(|f| f.points.clone())
            .unwrap_or_default();
        for (end, along) in [
            ("start", b.part_start),
            ("end", b.part_start + b.part_length),
        ] {
            match (
                point_along(&line, along),
                point_along(&line, along).and_then(nearest),
            ) {
                (Some(at), Some((d, block))) => println!(
                    "RAIL r62_bridge way {way} part {end} at ({:.1}, {:.1}) nearest crossing block ({:.1}, {:.1}) {d:.1} m",
                    at.0, at.1, block.0, block.1
                ),
                (None, _) => println!("RAIL r62_bridge way {way} part {end}: the way has no line"),
                (Some(_), None) => {
                    println!("RAIL r62_bridge way {way} part {end}: no crossing block");
                }
            }
        }
    }
    if !any {
        println!("RAIL r62_bridge way {way}: no road bridge of it");
    }
}
