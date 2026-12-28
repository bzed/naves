// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Measures a road rule of the buildings design before it is switched on. It runs the build's whole pipeline on a
//! project without the rule and with every way to build it, and prints them side by side. It needs
//! the project's data and the DayZ tools.
//!
//! `cargo run --release -p naves-export --example building-check streets <project dir> [dump dir]`
//! `cargo run --release -p naves-export --example building-check colours <project dir>`
//! `cargo run --release -p naves-export --example building-check follow <project dir> [dump dir]`
//! `cargo run --release -p naves-export --example building-check sites <project dir>`
//! `cargo run --release -p naves-export --example building-check models <project dir>`
//! `cargo run --release -p naves-export --example building-check heights <project dir>`
//! `cargo run --release -p naves-export --example building-check place <project dir>`
//!
//! `walls` is what the buildings change around them and what the build says of them: one build of the project with the
//! buildings, the power lines and the vegetation on, and the figures of the driveways that end at a wall, the wires over
//! a roof, the plants in front of a door and the time of the power stage, then the findings of the buildings by rule
//! and the section `buildings` of the report, with every landmark that was dropped.
//!
//! `place` builds the project (with the small streets and the water) and places the farms and single buildings as the
//! build will (design 6.7): the roads, rails, water, lots and placed models as obstacles, each group spread where the
//! ground takes it, then given its height and taken. It prints by kind of group who stays at their place, how far the
//! others move, who is dropped and why, what overlaps (nothing must) and the time. Nothing is written to the project.
//! With `NAVES_BUILDING_VARIANTS` set it also places step 5 once per variant — the earth a building may move, its reach,
//! the ground holding nothing — four at a time, a row for each, and says how the farms fare by the grade of the ground
//! they sit on.
//!
//! `heights` gives every main building a height (design 6.8) where it is on the map, alone, with all ground free (no
//! roads), and counts by kind of group those that need no earth, some, or get none; a refused one is tried up to
//! 30 m away, then with lower and smaller models.
//!
//! `sites` reads and groups the buildings of the project's copy of OpenStreetMap (design 6.3; without the user's
//! edits, and without the DayZ tools) and prints how many there are, what is left out and the groups and roles.
//!
//! `models` also gives each of them a model (design 6.5) from the catalogue of the installed DayZ Server, as if all
//! buildings were chosen and every model taken for variety had room. It prints the categories, the most used models
//! before and after variety, how many fit and random examples, to judge by eye. It lists every castle and palace with its
//! models (a palace with where its parts stand) and counts the buildings inside a `historic=castle` area that is none.
//!
//! `streets` is rule 1 of design 6.6, the small streets: junction pieces by kind, overlays and joins, components, road
//! length by family, the pieces of the 7 m road by colour, the steps at the ends of the decks, the pieces that lie off
//! the line of their road and the metres of line without a road, with the worst places of each build, lots by surface and
//! every lot whose surface changes (the rule must change none), findings by rule and the time. It is built with the brown 7 m
//! road, which is what the build takes, and with the grey one in its two variants ([`StreetPieces`]), and a number of a
//! grey one more than 5 % above the brown one's is marked `A` or `B`. With a dump directory it also writes `<run>-*.tsv` there: the findings, the roads
//! of the features, the measured pieces, the junction pieces with the end caps, the steps at the deck ends, the pieces
//! off their line and the lines without a road, to look places up.
//!
//! `colours` shows where the 7 m roads would be grey with the grey pieces, without a build: their length by colour,
//! where the colour changes, the changes near another one, and the short roads of one colour between roads of the other.
//!
//! `follow` is rules 2 to 4 of design 6.6, the farm roads, service roads and driveways, without a build: once as if all main
//! buildings and landmarks were built, and once with every third of them in villages and towns, as long as the choice
//! itself does not exist. It prints the roads and metres of each rule with the longest, the connected parts of the network
//! before and after, the chosen buildings that lost their nearest road (there must be none) and the time. With a
//! dump directory it writes every change to `<choice>-follow.tsv` there, and the roads and buildings to `<choice>-map.tsv`.
//!
//! The builds have no vegetation, forest objects and rocks ([`Stages::NO_PLANTS`]): no figure here is about them, and
//! planting the map in every build takes long.
//!
//! The project is built from, never written to by this tool; work on a copy all the same.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::cast_precision_loss,
    reason = "a developer tool; it talks to its user"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use naves_core::buildings::network::StreetClass;
use naves_core::buildings::network::{
    Extent, RoadChanges, Served, apply, at_lots, driveways, exempt, farm_roads, grey_roads,
    service_roads, street_classes,
};
use naves_core::buildings::{
    BuildingId, BuildingModel, BuildingPlan, BuildingReport, BuildingsBuilt, Built, Category,
    DropReason, EarthReport, Fault, Ground, Group, GroupKind, MOVE_MAX_M, ModelSet, NoHeight, Part,
    PlaceInput, Placed, PlacedBuilding, PlanInput, ReadSites, Role, Site, Standing, UserSites,
    check, check_built, fits, groups, held_ground, place, plan, provisional, read_sites, roles,
    shorter, smaller, whole,
};
use naves_core::catalog::{Family, LineKind, RoadLook};
use naves_core::dem::Dem;
use naves_core::edits::apply::apply_way_edits;
use naves_core::edits::ways::WayEdits;
use naves_core::features::{Feature, FeatureKind, road_features, small_streets};
use naves_core::fill::rng::hash_of;
use naves_core::flat::{Rect, segment_distance};
use naves_core::heightmap::{Heightmap, MapGeo, build_heightmap};
use naves_core::lot::LotArea;
use naves_core::lot::areas;
use naves_core::netclean::components;
use naves_core::objects::PlacedObject;
use naves_core::osm::{RawWay, assemble, land_from, ways_from};
use naves_core::osmcopy::project_data;
use naves_core::project::Project;
use naves_core::rail::point_along;
use naves_core::roadnet::{RoadGraph, build_graph, chains, polyline_length, split_rails};
use naves_core::stop::Stop;
use naves_core::surface::SurfaceClass;
use naves_core::surround::{BuiltLine, LineKind as MapKind};
use naves_core::validate::{Rule, Violation};
use naves_export::building_catalog::BuildingCatalog;
use naves_export::generate::{BuiltSpan, Generated, Stages, StreetPieces, generate_with};
use naves_export::tools::Tools;
use naves_formats::osm::OsmData;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: building-check streets <project dir> [dump dir] | colours <project dir> | follow <project dir> [dump dir] | sites <project dir> | models <project dir> | heights <project dir> | place <project dir> | walls <project dir>";

/// A piece further from its line than this is off it, in metres.
const OFF_LINE_M: f64 = 4.0;
/// A line without a road for longer than this is more than a rounded corner, in metres.
const BARE_M: f64 = 10.0;
/// Up to so many of the worst places are printed for each build; the dump has them all.
const WORST: usize = 15;

/// A rise of the findings of a rule by more than this share is to be looked into.
const LOOK_INTO: f64 = 0.05;

/// Prints what the buildings of the project are.
fn sites(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let started = Instant::now();
    let read = read_sites(&data, &frame, &project.scale);
    let read_s = started.elapsed().as_secs_f64();
    let started = Instant::now();
    let found = groups(&read.sites, &project.scale);
    let groups_s = started.elapsed().as_secs_f64();
    let started = Instant::now();
    let roles = roles(&read.sites, &found, &project.scale);
    let roles_s = started.elapsed().as_secs_f64();
    println!("sites: {}, skipped: {:?}", read.sites.len(), read.skipped);
    let mut kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for group in &found {
        let entry = kinds.entry(format!("{:?}", group.kind)).or_default();
        entry.0 += 1;
        entry.1 += group.members.len();
    }
    println!(
        "groups: {}; (groups, buildings) by kind: {kinds:?}",
        found.len()
    );
    let mut by_role: BTreeMap<String, usize> = BTreeMap::new();
    for role in &roles {
        *by_role.entry(format!("{role:?}")).or_default() += 1;
    }
    println!("roles: {by_role:?}");
    let around = read.sites.iter().filter(|s| s.around.is_some()).count();
    let inside = read.sites.iter().filter(|s| !s.inside.is_empty()).count();
    println!("with a land use around: {around}, with something inside: {inside}");
    println!("time: read {read_s:.3} s, groups {groups_s:.3} s, roles {roles_s:.3} s");
    Ok(())
}

/// A part of a through road of one colour: its road, colour, length, whether it goes on at each end in the other
/// colour, and the places of its ends.
struct Run {
    way: String,
    grey: bool,
    length_m: f64,
    goes_on: [bool; 2],
    ends: [(f64, f64); 2],
}

/// The parts of one colour of the 7 m roads, the shortest first.
fn runs_of(graph: &RoadGraph) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for chain in chains(graph) {
        let links: Vec<_> = chain
            .links
            .iter()
            .filter_map(|l| Some((graph.stretches.get(l.stretch)?, l.reversed)))
            .filter(|(s, _)| s.family == Family::Asf3)
            .collect();
        let mut last: Option<Run> = None;
        for (s, reversed) in links {
            let grey = s.look == RoadLook::Grey;
            let mut ends = [
                s.points.first().copied().unwrap_or_default(),
                s.points.last().copied().unwrap_or_default(),
            ];
            if reversed {
                ends.reverse();
            }
            let length_m = polyline_length(&s.points);
            if let Some(run) = last.as_mut().filter(|run| run.grey == grey) {
                run.length_m += length_m;
                run.ends[1] = ends[1];
                continue;
            }
            let goes_on = [last.is_some(), false];
            runs.extend(last.take().map(|mut run| {
                run.goes_on[1] = true;
                run
            }));
            last = Some(Run {
                way: s.id.clone(),
                grey,
                length_m,
                goes_on,
                ends,
            });
        }
        runs.extend(last);
    }
    runs.sort_by(|a, b| a.length_m.total_cmp(&b.length_m));
    runs
}

/// The whole roads of one colour that meet only roads of the other.
fn alone<'a>(graph: &RoadGraph, runs: &'a [Run]) -> Vec<&'a Run> {
    // the colours that meet each end of a whole road, by place
    let mut meeting: BTreeMap<(u64, u64), Vec<bool>> = BTreeMap::new();
    let key = |p: (f64, f64)| (p.0.to_bits(), p.1.to_bits());
    for s in graph.stretches.iter().filter(|s| s.family == Family::Asf3) {
        for p in [s.points.first(), s.points.last()].into_iter().flatten() {
            meeting
                .entry(key(*p))
                .or_default()
                .push(s.look == RoadLook::Grey);
        }
    }
    // how many roads of a colour meet at a place
    let count = |p: &(f64, f64), grey: bool| {
        let at = meeting.get(&key(*p)).map_or(&[][..], Vec::as_slice);
        at.iter().filter(|g| **g == grey).count()
    };
    runs.iter()
        .filter(|r| {
            // the road itself is the one of its colour at each of its ends
            r.goes_on == [false, false]
                && r.ends.iter().all(|p| count(p, r.grey) == 1)
                && r.ends.iter().any(|p| count(p, !r.grey) > 0)
        })
        .collect()
}

/// Prints where the 7 m roads change their colour (without the user's way edits).
fn colours(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let ways = ways_from(&data, frame.window(100.0)?);
    let mut features = road_features(&ways, &frame, project.map_size_m());
    small_streets(&mut features);
    let started = Instant::now();
    let graph = build_graph(&features);
    let read = read_sites(&data, &frame, &project.scale);
    let mut changes = RoadChanges::default();
    let rule = Instant::now();
    let found = groups(&read.sites, &project.scale);
    grey_roads(&graph, &read.sites, &found, &project.scale, &mut changes);
    let rule_s = rule.elapsed().as_secs_f64();
    let (roads, _) = split_rails(&graph);
    let after = apply(&roads, &changes);
    let all_s = started.elapsed().as_secs_f64();
    let runs = runs_of(&after);
    for (name, grey) in [("grey", true), ("brown", false)] {
        let metres: f64 = runs
            .iter()
            .filter(|r| r.grey == grey)
            .map(|r| r.length_m)
            .sum();
        println!("{name}: {:.1} km", metres / 1000.0);
    }
    println!(
        "nodes made by splits: {}",
        after.crossings.len() - roads.crossings.len()
    );
    let at: Vec<(f64, f64)> = runs
        .iter()
        .filter(|r| r.goes_on[1])
        .map(|r| r.ends[1])
        .collect();
    println!("changes of colour along a road: {}", at.len());
    let apart = |i: usize, p: &(f64, f64)| {
        let others = at.iter().enumerate().filter(move |(k, _)| *k != i);
        others
            .map(|(_, q)| (q.0 - p.0).hypot(q.1 - p.1))
            .fold(f64::INFINITY, f64::min)
    };
    let near = at.iter().enumerate().filter(|(i, p)| apart(*i, p) < 100.0);
    let near = near.count();
    println!("of them within 100 m of another one, on any road: {near}");
    let between: Vec<&Run> = runs.iter().filter(|r| r.goes_on == [true, true]).collect();
    let short = between.iter().filter(|r| r.length_m < 100.0).count();
    println!(
        "parts of a road between two changes: {}, under 100 m: {short}",
        between.len()
    );
    print_runs("shortest parts between two changes", &between);
    let tails: Vec<&Run> = runs
        .iter()
        .filter(|r| r.goes_on[0] != r.goes_on[1])
        .collect();
    print_runs(
        "shortest parts from a change to the end of the road",
        &tails,
    );
    print_runs(
        "shortest roads that meet only the other colour",
        &alone(&after, &runs),
    );
    println!(
        "time: groups and rule {rule_s:.3} s, with the graph, the sites and the changes made {all_s:.3} s"
    );
    Ok(())
}

fn print_runs(title: &str, runs: &[&Run]) {
    println!("{title} ({} in all):", runs.len());
    for r in runs.iter().take(WORST) {
        let ([a, b], colour) = (r.ends, if r.grey { "grey" } else { "brown" });
        println!(
            "  {:5.0} m {colour:<5} ({:.0}, {:.0}) to ({:.0}, {:.0}), {}",
            r.length_m, a.0, a.1, b.0, b.1, r.way
        );
    }
}

/// So far from a wall, in real metres, roads are looked for.
const AWAY_M: f64 = 150.0;

/// A road or driveway that a rule changed.
struct Told {
    rule: &'static str,
    length_m: f64,
    ends: [(f64, f64); 2],
    ways: Vec<i64>,
}

/// The network without the railways: only roads join.
fn road_components(graph: &RoadGraph) -> usize {
    components(&split_rails(graph).0)
}

/// How far each of the buildings `of` is from the nearest road a vehicle uses, in real metres from the wall, to a
/// quarter of a metre; None for one without a road within [`AWAY_M`]. Not the search of the rules, to check them.
#[expect(
    clippy::indexing_slicing,
    reason = "a developer tool; windows of two and one entry a building"
)]
fn away(graph: &RoadGraph, sites: &[Site], of: &[bool], horizontal: f64) -> Vec<Option<f64>> {
    let roads: Vec<Vec<(f64, f64)>> = graph
        .stretches
        .iter()
        .filter(|s| s.family.line_kind() == LineKind::Road)
        .filter(|s| s.drivable && !s.bridge && !s.tunnel)
        .map(|s| {
            let line = s.points.windows(2).flat_map(|pair| {
                let (a, b) = (pair[0], pair[1]);
                let steps = (polyline_length(pair) / horizontal / 0.25).ceil().max(1.0);
                let places = (0_u32..).map(f64::from).take_while(move |k| *k <= steps);
                places.map(move |k| {
                    let t = k / steps;
                    let on = |a: f64, b: f64| (a + t * (b - a)) / horizontal;
                    (on(a.0, b.0), on(a.1, b.1))
                })
            });
            line.collect()
        })
        .collect();
    let boxes: Vec<_> = roads
        .iter()
        .map(|line| {
            line.iter()
                .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                    [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
                })
        })
        .collect();
    let distance = |site: &Site| {
        let centre = (
            site.rect.centre.0 / horizontal,
            site.rect.centre.1 / horizontal,
        );
        let rect = Rect {
            centre,
            ..site.rect
        };
        let reach = rect.half.0.hypot(rect.half.1) + AWAY_M;
        let near = roads.iter().zip(&boxes).filter(|(_, b)| {
            b[0] <= centre.0 + reach
                && b[2] >= centre.0 - reach
                && b[1] <= centre.1 + reach
                && b[3] >= centre.1 - reach
        });
        let nearest = near
            .flat_map(|(line, _)| line)
            .map(|p| rect.distance(*p))
            .fold(f64::INFINITY, f64::min);
        (nearest <= AWAY_M).then_some(nearest)
    };
    sites
        .iter()
        .zip(of)
        .map(|(site, of)| of.then(|| distance(site)).flatten())
        .collect()
}

/// Prints what the rules for farm roads, service roads and driveways change (design 6.6, rules 2 to 4) for two choices
/// of buildings, without a build. With a dump directory every change is written there, with the map to look it up.
#[expect(
    clippy::indexing_slicing,
    reason = "a developer tool; one entry a building"
)]
fn follow(dir: &Path, dump: Option<&Path>) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let window = frame.window(100.0)?;
    let ways = ways_from(&data, window);
    let (ways, _) = apply_way_edits(&ways, &WayEdits::load(dir)?);
    let mut features = road_features(&ways, &frame, project.map_size_m());
    small_streets(&mut features);
    let graph = build_graph(&features);
    let (lots, _) = areas(&land_from(&data, window), &frame);
    let sites = read_sites(&data, &frame, &project.scale).sites;
    let found = groups(&sites, &project.scale);
    let roles = roles(&sites, &found, &project.scale);
    let classes = street_classes(&ways);
    let main: Vec<bool> = roles.iter().map(|r| *r != Role::Outbuilding).collect();
    let mut third = main.clone();
    let towns = found
        .iter()
        .filter(|g| matches!(g.kind, GroupKind::Village | GroupKind::Town));
    let mut of_towns: Vec<usize> = towns.flat_map(|g| g.members.iter().copied()).collect();
    of_towns.retain(|&i| main[i]);
    of_towns.sort_unstable();
    for (n, i) in of_towns.into_iter().enumerate() {
        third[i] = n % 3 == 0;
    }
    println!(
        "roads: {} in {} parts, lots: {}, buildings: {}",
        graph.stretches.len(),
        road_components(&graph),
        lots.len(),
        sites.len()
    );
    for (name, chosen) in [("all", &main), ("third", &third)] {
        let served = Served {
            sites: &sites,
            groups: &found,
            chosen,
            classes: &classes,
            scale: &project.scale,
        };
        let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
        let (untouched, at_lots) = (exempt(&lots, cell_m), at_lots(&lots, cell_m));
        let mut out = RoadChanges::default();
        let started = Instant::now();
        farm_roads(&graph, &served, &untouched, &at_lots, &mut out);
        let farm_s = started.elapsed().as_secs_f64();
        driveways(&features, &served, &lots, &mut out);
        let driveways_s = started.elapsed().as_secs_f64() - farm_s;
        service_roads(&graph, &features, &served, &untouched, &mut out);
        let all_s = started.elapsed().as_secs_f64();
        let after = apply(&graph, &out);
        println!(
            "\n{name}: {} buildings chosen; components {} before, {} after",
            chosen.iter().filter(|c| **c).count(),
            road_components(&graph),
            road_components(&after)
        );
        let horizontal = project.scale.horizontal;
        let before = away(&graph, &sites, chosen, horizontal);
        let now = away(&after, &sites, chosen, horizontal);
        print_lost(&sites, &before, &now);
        let told = told(&features, &graph, &out);
        print_told(&told);
        let orphans = orphans(&features, &graph, &after, &out);
        println!(
            "places where a driveway or aisle that stays met a road and now meets none (there must be none): {orphans:?}"
        );
        println!(
            "time: {all_s:.3} s (farm roads {farm_s:.3}, driveways {driveways_s:.3}, service roads {:.3})",
            all_s - farm_s - driveways_s
        );
        if let Some(dump) = dump {
            write_changes(dump, name, &told)?;
            write_map(dump, name, &sites, chosen, &features)?;
        }
    }
    Ok(())
}

/// Prints the chosen buildings whose nearest road is farther away than before.
#[expect(
    clippy::indexing_slicing,
    reason = "a developer tool; one entry a building"
)]
fn print_lost(sites: &[Site], before: &[Option<f64>], now: &[Option<f64>]) {
    for (what, from, to) in [
        ("within 40 m, there must be none", 0.0, 40.0),
        ("farther away", 40.0, AWAY_M),
    ] {
        let lost: Vec<usize> = (0..sites.len())
            .filter(|&i| {
                before[i].is_some_and(|b| {
                    (b > from || from <= 0.0) && b <= to && now[i].is_none_or(|n| n > b + 0.3)
                })
            })
            .collect();
        println!(
            "chosen buildings that lost their nearest road ({what}): {}",
            lost.len()
        );
        for &i in lost.iter().take(WORST) {
            let (id, (x, y)) = (sites[i].id, sites[i].rect.centre);
            println!(
                "  {id:?} at ({x:.0}, {y:.0}): {:?} m, then {:?} m",
                before[i], now[i]
            );
        }
    }
}

/// Prints the number and length of the changes of each rule, with the longest.
fn print_told(told: &[Told]) {
    let mut by_rule: BTreeMap<&str, Vec<&Told>> = BTreeMap::new();
    for t in told {
        by_rule.entry(t.rule).or_default().push(t);
    }
    for (rule, list) in &by_rule {
        let metres: f64 = list.iter().map(|t| t.length_m).sum();
        println!(
            "{rule}: {}, {:.2} km; the longest:",
            list.len(),
            metres / 1000.0
        );
        for t in list.iter().take(10) {
            let [a, b] = t.ends;
            println!(
                "  {:5.0} m ({:.0}, {:.0}) to ({:.0}, {:.0}), ways {:?}",
                t.length_m, a.0, a.1, b.0, b.1, t.ways
            );
        }
    }
}

/// Writes every change to `<name>-follow.tsv`.
fn write_changes(dump: &Path, name: &str, told: &[Told]) -> Result<()> {
    let mut text = String::from("rule\tmetres\tx0\ty0\tx1\ty1\tways\n");
    for t in told {
        let [a, b] = t.ends;
        writeln!(
            text,
            "{}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:?}",
            t.rule, t.length_m, a.0, a.1, b.0, b.1, t.ways
        )?;
    }
    std::fs::create_dir_all(dump)?;
    std::fs::write(dump.join(format!("{name}-follow.tsv")), text)?;
    Ok(())
}

/// Writes the map around the changes to `<name>-map.tsv`, to draw a place: ways with their points, buildings with their
/// real sizes.
#[expect(
    clippy::indexing_slicing,
    reason = "a developer tool; one entry a building"
)]
fn write_map(
    dump: &Path,
    name: &str,
    sites: &[Site],
    chosen: &[bool],
    features: &[Feature],
) -> Result<()> {
    let mut text = String::new();
    for (i, site) in sites.iter().enumerate() {
        let state = if chosen[i] { "built" } else { "dropped" };
        writeln!(text, "{state}\t{:?}\t{:?}", site.id, site.rect.corners())?;
    }
    for f in features {
        let kind = match f.kind {
            FeatureKind::Road { family, .. } => format!("{family:?}"),
            FeatureKind::Path { street, .. } => format!("path {street}"),
            _ => continue,
        };
        writeln!(text, "{kind}\t{}\t{:?}", f.way_id, f.points)?;
    }
    std::fs::write(dump.join(format!("{name}-map.tsv")), text)?;
    Ok(())
}

/// The changes, the longest first. Of a cut the part that goes is told.
fn told(features: &[Feature], graph: &RoadGraph, out: &RoadChanges) -> Vec<Told> {
    let mut told = Vec::new();
    let mut add = |name: [&'static str; 2], points: &[(f64, f64)], extent, ways: Vec<i64>| {
        let total = polyline_length(points);
        let (rule, (from, to)) = match extent {
            Extent::Remove => (name[0], (0.0, total)),
            Extent::Cut { from_m, to_m } if from_m > 0.0 && total - to_m < 0.01 => {
                (name[1], (0.0, from_m))
            }
            Extent::Cut { to_m, .. } => (name[1], (to_m, total)),
        };
        told.push(Told {
            rule,
            length_m: to - from,
            ends: [point_along(points, from), point_along(points, to)],
            ways,
        });
    };
    for s in &graph.stretches {
        let Some(change) = out.stretches.get(&s.id) else {
            continue;
        };
        if change.gravel.is_some() {
            add(["gravel", ""], &s.points, Extent::Remove, s.made_of());
        }
        if let Some((_, extent)) = change.extent {
            add(
                ["service road removed", "service road cut"],
                &s.points,
                extent,
                s.made_of(),
            );
        }
    }
    for f in features {
        if let Some(extent) = out.driveways.get(&f.id) {
            add(
                ["driveway removed", "driveway cut"],
                &f.points,
                *extent,
                vec![f.way_id],
            );
        }
    }
    told.sort_by(|a, b| {
        a.rule
            .cmp(b.rule)
            .then(b.length_m.total_cmp(&a.length_m))
            .then(a.ways.cmp(&b.ways))
    });
    told
}

/// The driveways and aisles that stay, in the part that stays, and met a road at a place where there is none any more.
#[expect(
    clippy::indexing_slicing,
    reason = "a developer tool; windows of two and one point more each time"
)]
fn orphans(
    features: &[Feature],
    graph: &RoadGraph,
    after: &RoadGraph,
    out: &RoadChanges,
) -> Vec<(i64, (f64, f64))> {
    let on = |graph: &RoadGraph, p: (f64, f64)| {
        let roads = graph.stretches.iter();
        roads
            .filter(|s| s.family.line_kind() == LineKind::Road)
            .any(|s| {
                s.points
                    .windows(2)
                    .any(|w| segment_distance(p, w[0], w[1]) < 0.01)
            })
    };
    let mut lost = Vec::new();
    for f in features {
        if !matches!(f.kind, FeatureKind::Path { street: true, .. }) {
            continue;
        }
        let (from, to) = match out.driveways.get(&f.id) {
            Some(Extent::Remove) => continue,
            Some(Extent::Cut { from_m, to_m }) => (*from_m, *to_m),
            None => (0.0, f64::INFINITY),
        };
        for (n, &p) in f.points.iter().enumerate() {
            let at = polyline_length(&f.points[..=n]);
            if from - 0.01 <= at && at <= to + 0.01 && on(graph, p) && !on(after, p) {
                lost.push((f.way_id, p));
            }
        }
    }
    lost
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(command), Some(dir)) = (args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    if command == "sites" {
        return sites(Path::new(&dir));
    }
    if command == "colours" {
        return colours(Path::new(&dir));
    }
    if command == "follow" {
        return follow(Path::new(&dir), args.next().as_deref().map(Path::new));
    }
    if command == "models" {
        return models(Path::new(&dir));
    }
    if command == "heights" {
        return heights(Path::new(&dir));
    }
    if command == "place" {
        return stage(Path::new(&dir));
    }
    if command == "walls" {
        return walls(Path::new(&dir));
    }
    if command != "streets" {
        return Err(USAGE.into());
    }
    let dump = args.next();
    let dir = Path::new(&dir);
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let mut runs = Vec::new();
    for (name, pieces) in RUNS {
        eprintln!("building: {name}");
        // without the fits kept from earlier builds, so that the times compare
        let stages = Stages {
            small_streets: pieces.is_some(),
            street_pieces: pieces.unwrap_or_default(),
            cache: false,
            ..Stages::NO_PLANTS
        };
        let started = Instant::now();
        let out = generate_with(dir, &project, &tools, stages, &|_| {})?;
        runs.push((out, started.elapsed().as_secs_f64()));
    }
    if let (Some(dump), Some((first, _))) = (&dump, runs.first()) {
        for ((name, _), (out, _)) in RUNS.iter().zip(&runs) {
            write_dump(Path::new(dump), name, out, first)?;
        }
    }
    print_table(&runs);
    let outs: Vec<&Generated> = runs.iter().map(|r| &r.0).collect();
    print_lots(&outs);
    Ok(())
}

/// Where `model` stands on `site`: in the middle of it, long side along long side.
fn scaled_place<'a>(site: &Site, model: &'a BuildingModel) -> Placed<'a> {
    let angle = |v: (f64, f64)| v.1.atan2(v.0);
    let yaw = angle(model.shape.rect.along) - angle(site.rect.along);
    let (sin, cos) = yaw.sin_cos();
    let (x, z) = model.shape.rect.centre;
    Placed {
        model,
        at: (
            site.rect.centre.0 - (x * cos + z * sin),
            site.rect.centre.1 - (z * cos - x * sin),
        ),
        yaw,
    }
}

/// How far a refused building is tried elsewhere, the distance of the rings and the directions on each.
const MOVE_REACH_M: f64 = 30.0;
const RING_M: f64 = 2.0;
const DIRECTIONS: u32 = 16;

/// The places on rings around the one of `part`, the nearest first.
fn rings(part: Placed<'_>) -> impl Iterator<Item = Placed<'_>> {
    (1..)
        .map(|ring| RING_M * f64::from(ring))
        .take_while(|r| *r <= MOVE_REACH_M)
        .flat_map(move |r| {
            (0..DIRECTIONS).map(move |d| {
                let turn = f64::from(d) * std::f64::consts::TAU / f64::from(DIRECTIONS);
                let (sin, cos) = turn.sin_cos();
                Placed {
                    at: (part.at.0 + r * sin, part.at.1 + r * cos),
                    ..part
                }
            })
        })
}

/// The models `next` gives after `model`, one after the other, until none is left.
fn after<'a>(
    model: &'a BuildingModel,
    set: &ModelSet<'a>,
    next: impl Fn(&BuildingModel, &ModelSet<'a>) -> Option<&'a BuildingModel>,
) -> Vec<&'a BuildingModel> {
    std::iter::successors(next(model, set), |m| next(m, set))
        .take(2000)
        .collect()
}

/// What became of the main buildings of one kind of group.
#[derive(Default)]
struct Tally {
    all: usize,
    unshaped: usize,
    shaped: usize,
    without: usize,
    /// By [`NoHeight`]: refused, of those stand moved, of the rest stand with another model.
    too_much: [usize; 3],
    fixed: [usize; 3],
    step_m: f64,
    over_step: usize,
}

impl Tally {
    fn add(&mut self, other: &Tally) {
        self.all += other.all;
        self.unshaped += other.unshaped;
        self.shaped += other.shaped;
        self.without += other.without;
        self.over_step += other.over_step;
        self.step_m = self.step_m.max(other.step_m);
        for (sum, n) in self.too_much.iter_mut().zip(other.too_much) {
            *sum += n;
        }
        for (sum, n) in self.fixed.iter_mut().zip(other.fixed) {
            *sum += n;
        }
    }
}

/// The lowest ground of `map` under the rectangle of `part`.
fn lowest_under(map: &Heightmap, part: &Placed) -> f64 {
    const STEPS: u32 = 24;
    let (sin, cos) = part.yaw.sin_cos();
    let [first, second, third, fourth] = part.model.shape.rect.corners();
    let mix = |a: f64, b: f64, t: u32| a + (b - a) * f64::from(t) / f64::from(STEPS);
    let mut lowest = f64::INFINITY;
    for i in 0..=STEPS {
        for j in 0..=STEPS {
            let x = mix(mix(first.0, second.0, i), mix(fourth.0, third.0, i), j);
            let z = mix(mix(first.1, second.1, i), mix(fourth.1, third.1, i), j);
            let h = map.sample_game(part.at.0 + x * cos + z * sin, part.at.1 + z * cos - x * sin);
            lowest = lowest.min(h);
        }
    }
    lowest
}

fn print_heights(name: &str, mut heights: Vec<f64>) {
    heights.sort_by(f64::total_cmp);
    let at = |share: usize| {
        let i = heights.len().saturating_sub(1) * share / 100;
        heights.get(i).copied().unwrap_or(0.0)
    };
    let over = |m: f64| heights.iter().filter(|h| **h > m).count();
    println!(
        "zero over the lowest ground, {name} ({}): median {:.2}, 90 % {:.2}, max {:.2} m; over 1 m {}, over 1.5 m {}",
        heights.len(),
        at(50),
        at(90),
        at(100),
        over(1.0),
        over(1.5)
    );
}

/// The buildings that change the most ground, from (vertices changed, cubic metres, building).
fn print_wide(mut wide: Vec<(usize, f64, BuildingId)>) {
    wide.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
    println!("most vertices changed by one building (vertices, m3, building):");
    for (vertices, earth, id) in wide.iter().take(10) {
        println!("  {vertices}, {earth:.0}, {id:?}");
    }
    wide.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.2.cmp(&b.2)));
    println!("most earth moved for one building:");
    for (vertices, earth, id) in wide.iter().take(10) {
        println!("  {vertices}, {earth:.0}, {id:?}");
    }
    let share = |n: usize| {
        let mut of: Vec<usize> = wide.iter().map(|w| w.0).collect();
        of.sort_unstable();
        of.get(of.len().saturating_sub(1) * n / 100).copied()
    };
    println!(
        "vertices changed: median {:?}, 99 % {:?}",
        share(50),
        share(99)
    );
}

/// Whether a refused building stands on the rings around its place, and if not, whether a lower or smaller model
/// stands, where it is or on the rings.
fn elsewhere<'a>(
    ground: &Ground,
    site: &Site,
    model: &'a BuildingModel,
    set: &ModelSet<'a>,
) -> (bool, bool) {
    let stands = |part: Placed| ground.seat(&[part], MOVE_MAX_M).is_ok();
    let moved = rings(scaled_place(site, model)).any(stands);
    let other = !moved
        && after(model, set, shorter)
            .into_iter()
            .chain(after(model, set, smaller))
            .any(|m| {
                let part = scaled_place(site, m);
                stands(part) || rings(part).any(stands)
            });
    (moved, other)
}

/// Gives every main building a height where it is, alone, with all ground free (design 6.8), and counts. A refused
/// one is tried on the rings around it, then with the lower and the smaller models of its category.
#[expect(
    clippy::too_many_lines,
    reason = "a developer tool: the seat of every main building, and the figures it gives"
)]
fn heights(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let tools = Tools::locate()?;
    let dem_files: Vec<_> = project.sources.dem.iter().map(|p| dir.join(p)).collect();
    let map = build_heightmap(&project, &Dem::open(&dem_files)?)?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let inputs = inputs(dir, &project, &data, &frame)?;
    let sites = &inputs.read.sites;
    let found = groups(sites, &project.scale);
    let all_roles = roles(sites, &found, &project.scale);
    let set = ModelSet::new(catalog.models());
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let user = UserSites::default();
    let plan = plan_of(&inputs, &project, catalog.models(), &user, cell_m);
    let choices = choices(
        &plan,
        sites,
        &found,
        &all_roles,
        &set,
        project.buildings.seed,
    );
    let ground = Ground::new(&map, &vec![false; map.h.len()]);
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let (mut seconds, mut tried) = (0.0, 0_u32);
    let (mut unshaped, mut shaped, mut faults) = (Vec::new(), Vec::new(), 0_usize);
    // (vertices changed, cubic metres cut and filled, building) of each shaped one
    let mut wide: Vec<(usize, f64, BuildingId)> = Vec::new();
    for (site, choice) in sites.iter().zip(&choices) {
        // a village or a town is not chosen yet: it has no category and no model
        if choice.standing.role != Role::Main || choice.wanted.is_none() {
            continue;
        }
        let tally = tallies
            .entry(format!("{:?}", choice.standing.group))
            .or_default();
        tally.all += 1;
        let Some(model) = choice.model else {
            tally.without += 1;
            continue;
        };
        let part = scaled_place(site, model);
        let started = Instant::now();
        let outcome = ground.seat(&[part], MOVE_MAX_M);
        seconds += started.elapsed().as_secs_f64();
        tried += 1;
        let why = match outcome {
            Ok(found) => {
                tally.step_m = tally.step_m.max(found.step_m);
                tally.over_step += usize::from(found.step_m > 0.4 + 1e-3);
                let finished = found.shaped.then(|| {
                    let mut own = ground.clone();
                    own.take(&found);
                    let (finished, earth) = own.finish();
                    let changed = map.h.iter().zip(&finished.h);
                    let changed = changed.filter(|(a, b)| (**a - **b).abs() > 1e-3).count();
                    wide.push((changed, earth.cut_m3 + earth.fill_m3, site.id));
                    finished
                });
                let terrain = finished.as_ref().unwrap_or(&map);
                faults += usize::from(check(terrain, &[part], found.zero_m).is_some());
                let height = found.zero_m - lowest_under(terrain, &part);
                if found.shaped {
                    tally.shaped += 1;
                    shaped.push(height);
                } else {
                    tally.unshaped += 1;
                    unshaped.push(height);
                }
                continue;
            }
            Err(why) => why,
        };
        let (moved, other) = elsewhere(&ground, site, model, &set);
        let counts = match why {
            NoHeight::TooMuchEarth => &mut tally.too_much,
            NoHeight::Fixed => &mut tally.fixed,
        };
        for (count, add) in counts.iter_mut().zip([true, moved, other]) {
            *count += usize::from(add);
        }
    }
    let mut sum = Tally::default();
    for tally in tallies.values() {
        sum.add(tally);
    }
    tallies.insert("all".to_string(), sum);
    println!(
        "main buildings by group: all, unshaped, shaped, without a model | refused, stands moved, then with another \
         model: TooMuchEarth, Fixed, both | largest step, over 0.4 m"
    );
    for (name, t) in &tallies {
        let both: Vec<usize> = t.too_much.iter().zip(t.fixed).map(|(a, b)| a + b).collect();
        println!(
            "  {name}: {}, {}, {}, {} | {:?}, {:?}, {both:?} | {:.2}, {}",
            t.all, t.unshaped, t.shaped, t.without, t.too_much, t.fixed, t.step_m, t.over_step
        );
    }
    print_heights("unshaped", unshaped);
    print_heights("shaped", shaped);
    println!("seated buildings that check finds at fault: {faults}");
    print_wide(wide);
    println!(
        "seat: {:.1} us each at the own place, {} m cells",
        seconds * 1e6 / f64::from(tried.max(1)),
        map.cell_m
    );
    Ok(())
}

/// What the two steps of the stage read of a project: the roads as built, the lots and the buildings.
struct Inputs {
    features: Vec<Feature>,
    graph: RoadGraph,
    lots: Vec<LotArea>,
    classes: BTreeMap<i64, StreetClass>,
    read: ReadSites,
}

/// The roads and the buildings of `dir`, as [`plan`] reads them: the ways with the hand-made edits of `edits/ways.toml`,
/// the small streets, the graph of them, the lots and the sites of OpenStreetMap.
fn inputs(dir: &Path, project: &Project, data: &OsmData, frame: &MapGeo) -> Result<Inputs> {
    let window = frame.window(100.0)?;
    let ways = ways_from(data, window);
    let (ways, _) = apply_way_edits(&ways, &WayEdits::load(dir)?);
    let mut features = road_features(&ways, frame, project.map_size_m());
    small_streets(&mut features);
    let graph = build_graph(&features);
    let (lots, _) = areas(&land_from(data, window), frame);
    Ok(Inputs {
        features,
        graph,
        lots,
        classes: street_classes(&ways),
        read: read_sites(data, frame, &project.scale),
    })
}

/// The plan of a map ([`plan`]), from what [`inputs`] read and the models of the catalogue.
fn plan_of<'a>(
    inputs: &'a Inputs,
    project: &'a Project,
    models: &'a [BuildingModel],
    user: &'a UserSites,
    cell_m: f64,
) -> BuildingPlan<'a> {
    plan(&PlanInput {
        sites: &inputs.read,
        graph: &inputs.graph,
        classes: &inputs.classes,
        features: &inputs.features,
        lots: &inputs.lots,
        models,
        user,
        settings: &project.buildings,
        scale: &project.scale,
        cell_m,
    })
}

/// The name of a kind of group in the figures.
fn kind_name(kind: Option<GroupKind>) -> String {
    kind.map_or_else(|| "none".to_string(), |kind| format!("{kind:?}"))
}

/// The figures of [`plan`]: the groups, the chosen ones and what the rules change on the roads. Gives the chosen ones
/// by kind of group.
fn plan_figures(
    plan: &BuildingPlan<'_>,
    read: &ReadSites,
    kind_of: &BTreeMap<BuildingId, Option<GroupKind>>,
) -> BTreeMap<String, usize> {
    let mut groups: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for group in &plan.groups {
        let entry = groups.entry(kind_name(Some(group.kind))).or_default();
        entry.0 += 1;
        entry.1 += group.members.len();
    }
    println!(
        "sites: {} read, skipped {:?}; groups and their buildings: {groups:?}",
        read.sites.len(),
        read.skipped
    );
    let mut chosen: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (i, slot) in plan.chosen.iter().enumerate() {
        let name = kind_name(
            read.sites
                .get(i)
                .and_then(|site| kind_of.get(&site.id).copied().flatten()),
        );
        let entry = chosen.entry(name).or_default();
        entry.1 += 1;
        entry.0 += usize::from(slot.is_some());
    }
    println!("chosen of the sites read, by kind: {chosen:?}");
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for (_, reason) in &plan.dropped {
        *why.entry(format!("{reason:?}")).or_default() += 1;
    }
    println!("not chosen: {why:?}");
    let mut gravel: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut cut: BTreeMap<&'static str, usize> = BTreeMap::new();
    for change in plan.changes.stretches.values() {
        if let Some(rule) = change.gravel {
            *gravel.entry(rule.id()).or_default() += 1;
        }
        if let Some((rule, _)) = &change.extent {
            *cut.entry(rule.id()).or_default() += 1;
        }
    }
    println!(
        "roads: gravel {gravel:?}, cut or removed {cut:?}, driveways {}",
        plan.changes.driveways.len()
    );
    chosen
        .into_iter()
        .map(|(name, (chosen, _))| (name, chosen))
        .collect()
}

/// The figures of [`place`]: what stands by kind of group, how far it moved, the ground under it and what it dropped.
/// Gives what stands by kind, so that two runs can be compared. `chosen_by_kind` is the line of the plan, which a run
/// of the build's own stage does not give here.
fn print_placed(
    buildings: &[PlacedBuilding],
    dropped_buildings: &[(BuildingId, DropReason)],
    earth: &EarthReport,
    kind_of: &BTreeMap<BuildingId, Option<GroupKind>>,
    chosen_by_kind: Option<&BTreeMap<String, usize>>,
) -> BTreeMap<String, usize> {
    let mut placed: BTreeMap<String, usize> = BTreeMap::new();
    let mut moved: Vec<f64> = Vec::new();
    let (mut gap, mut step) = (0.0_f64, 0.0_f64);
    for building in buildings {
        *placed
            .entry(kind_name(kind_of.get(&building.id).copied().flatten()))
            .or_default() += 1;
        moved.push(building.moved_m);
        gap = gap.max(building.gap_m);
        step = step.max(building.step_m);
    }
    if let Some(chosen) = chosen_by_kind {
        print!("chosen {chosen:?}, ");
    }
    println!("standing {placed:?}");
    moved.sort_by(f64::total_cmp);
    let at = |share: usize| {
        moved
            .get(moved.len().saturating_sub(1) * share / 100)
            .copied()
            .unwrap_or(0.0)
    };
    println!(
        "moved from the wish: median {:.2}, 90 % {:.2}, max {:.2} m; worst gap {gap:.2} m, worst step {step:.2} m",
        at(50),
        at(90),
        at(100)
    );
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    for (id, reason) in dropped_buildings {
        *dropped
            .entry(format!(
                "{} {reason:?}",
                kind_name(kind_of.get(id).copied().flatten())
            ))
            .or_default() += 1;
    }
    println!("dropped, by kind and reason: {dropped:?}");
    println!(
        "earth: {} pads, {:.0} m3 cut, {:.0} m3 filled, worst {:.2} m",
        earth.pads, earth.cut_m3, earth.fill_m3, earth.worst_m
    );
    placed
}

/// What the buildings change around them (design 6.7 and 6.9), in one build of the project with the buildings, the power
/// lines and the vegetation on: the driveways that end at a wall, the wires over a roof, the plants in front of a door,
/// the poles the lines moved or added and the time of the power stage.
fn walls(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let inputs = inputs(dir, &project, &data, &frame)?;
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let stages = Stages {
        buildings: true,
        power: true,
        vegetation: true,
        keep_surroundings: true,
        small_streets: true,
        water: true,
        ..Stages::NO_PLANTS
    };
    eprintln!("building the map with the buildings, the power lines and the plants");
    let started = Instant::now();
    let (out, times) = naves_export::timing::with_timings(|| {
        generate_with(dir, &project, &tools, stages, &|_| {})
    });
    let out = out?;
    println!("map built in {:.0} s", started.elapsed().as_secs_f64());
    let Some(stage) = out.buildings.as_ref() else {
        return Err("the building stage did not run".into());
    };
    let standing: BTreeSet<BuildingId> = stage.buildings.iter().map(|b| b.id).collect();
    println!(
        "buildings: {} stand of {} chosen of {} read, {} faults",
        standing.len(),
        stage.chosen,
        stage.read,
        stage.faults.len()
    );
    // the plants: in front of a door, and inside a building
    let mut in_front = 0;
    let mut inside_building = 0;
    for plant in &out.vegetation {
        let at = (plant.x, plant.y);
        for building in &stage.buildings {
            if building.fronts.iter().any(|front| front.contains(at)) {
                in_front += 1;
            }
            if ring_holds(&building.outline, at) {
                inside_building += 1;
            }
        }
    }
    println!(
        "plants: {in_front} of {} stand in front of a door, {inside_building} inside a building, {} fronts",
        out.vegetation.len(),
        stage
            .buildings
            .iter()
            .map(|b| b.fronts.len())
            .sum::<usize>()
    );
    if let Some(report) = out.power_report.as_ref() {
        let low: Vec<&Violation> = out
            .violations
            .iter()
            .filter(|violation| violation.rule == Rule::PowerWireLow)
            .collect();
        let roofs = low
            .iter()
            .filter(|violation| violation.message.contains("a roof"))
            .count();
        println!(
            "power: {} poles ({} added, {} moved), {} wires, {} spans without wires, {} findings of a low wire, \
             {roofs} of them name a roof",
            report.poles,
            report.added,
            report.moved,
            report.wires,
            report.spans_without_wires,
            low.len()
        );
    } else {
        println!("power: the stage did not run");
    }
    let power_s = times
        .stats()
        .get("stage.power")
        .map_or(0.0, |stat| stat.total.as_secs_f64());
    println!("power stage: {power_s:.1} s");
    driveways_at_walls(&inputs, &project, &tools, &out, cell_m)
}

/// The driveways of the plan, and what the walls of the buildings that stand made of them in the build: how many stay
/// whole, how many end at a wall and how many go, with their metres, and how many of those the build cut have both ends
/// within a metre of a built road or of another path — there the part behind the house goes too, although a way of its
/// own reaches that end.
fn driveways_at_walls(
    inputs: &Inputs,
    project: &Project,
    tools: &Tools,
    out: &Generated,
    cell_m: f64,
) -> Result<()> {
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let user = UserSites::default();
    let plan = plan_of(inputs, project, catalog.models(), &user, cell_m);
    // the driveways the plan keeps: what stays of them before a wall is looked at
    let mut features = inputs.features.clone();
    naves_core::buildings::network::cut_driveways(&mut features, &plan.changes);
    let planned: BTreeMap<String, Vec<(f64, f64)>> = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { street: true, .. }))
        .map(|f| (f.id.clone(), f.points.clone()))
        .collect();
    // what the build made of them: no cutting again, so the figures are those of the build
    let left: BTreeMap<&str, f64> = out
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }))
        .map(|f| (f.id.as_str(), polyline_length(&f.points)))
        .collect();
    let ways = out
        .surroundings
        .as_ref()
        .map_or(&[][..], |s| s.lines.as_slice());
    let mut whole = 0;
    let mut shorter = 0;
    let mut gone = 0;
    let mut metres = 0.0;
    let mut both = 0;
    for (id, points) in &planned {
        let planned_m = polyline_length(points);
        let cut = match left.get(id.as_str()) {
            Some(&now) if planned_m - now < 0.01 => {
                whole += 1;
                false
            }
            Some(&now) => {
                shorter += 1;
                metres += planned_m - now;
                true
            }
            None => {
                gone += 1;
                true
            }
        };
        if cut && reaches_a_way_twice(ways, points, id) {
            both += 1;
        }
    }
    println!(
        "driveways: {} kept by the plan, {whole} stay whole, {shorter} end at a wall ({metres:.0} m gone), {gone} go, \
         {both} of the {} cut come within {AT_A_WAY_M} m of a road or a path at both ends",
        planned.len(),
        shorter + gone
    );
    print_findings(out);
    if let Some(report) = out.building_report.as_ref() {
        print_section(report);
    }
    Ok(())
}

/// The findings of the buildings, one line per rule of them (design 6.10).
fn print_findings(out: &Generated) {
    const RULES: [Rule; 7] = [
        Rule::LandmarkDropped,
        Rule::BuildingNoFreeEntrance,
        Rule::BuildingPadAtLimit,
        Rule::BuildingCategoryWithoutModel,
        Rule::BuildingModelMissing,
        Rule::BuildingStep,
        Rule::BuildingCheck,
    ];
    for rule in RULES {
        let told: Vec<&Violation> = out
            .violations
            .iter()
            .filter(|violation| violation.rule == rule)
            .collect();
        println!("findings: {} {}", told.len(), rule.id());
    }
}

/// The `buildings` section of the report, with the lists of ids and of models left out (those are for people who copy
/// an id from the report itself), then every landmark that was dropped.
fn print_section(report: &BuildingReport) {
    let mut section = match serde_json::to_value(report) {
        Ok(section) => section,
        Err(why) => {
            println!("report: the section cannot be written ({why})");
            return;
        }
    };
    if let Some(object) = section.as_object_mut() {
        for key in ["dropped_buildings", "models"] {
            if let Some(list) = object.get(key).and_then(serde_json::Value::as_array) {
                let count = list.len();
                object.insert(key.to_string(), serde_json::json!(count));
            }
        }
    }
    match serde_json::to_string_pretty(&section) {
        Ok(text) => println!("{text}"),
        Err(_) => println!("{section}"),
    }
    for landmark in &report.landmarks_dropped {
        println!(
            "landmark dropped: {} {} ({})",
            landmark.id,
            landmark.name.as_deref().unwrap_or("without a name"),
            landmark.reason
        );
    }
}

/// How near an end of a driveway counts as reaching a way, in map metres.
const AT_A_WAY_M: f64 = 1.0;

/// Whether both ends of `points` come within [`AT_A_WAY_M`] of a built road or of another path than `id`.
fn reaches_a_way_twice(lines: &[BuiltLine], points: &[(f64, f64)], id: &str) -> bool {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return false;
    };
    [first, last]
        .iter()
        .all(|&end| reaches_a_way(lines, end, id))
}

/// Whether `at` comes within [`AT_A_WAY_M`] of a run of a built road or of another path than `id`.
fn reaches_a_way(lines: &[BuiltLine], at: (f64, f64), id: &str) -> bool {
    lines.iter().any(|line| {
        matches!(line.kind, MapKind::Road | MapKind::Path)
            && line.id != id
            && line
                .built
                .iter()
                .any(|run| distance_to_run(run, at) <= AT_A_WAY_M)
    })
}

/// How far `at` is from the line `run`, or infinite for a line without a point.
fn distance_to_run(run: &[(f64, f64)], at: (f64, f64)) -> f64 {
    match run {
        [only] => (at.0 - only.0).hypot(at.1 - only.1),
        _ => run
            .windows(2)
            .filter_map(|pair| match pair {
                &[a, b] => Some(segment_distance(at, a, b)),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min),
    }
}

/// Whether `p` lies inside the ring `ring`.
fn ring_holds(ring: &[(f64, f64)], (px, py): (f64, f64)) -> bool {
    let mut inside = false;
    for (&(xa, ya), &(xb, yb)) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (ya > py) != (yb > py) && px < xa + (py - ya) / (yb - ya) * (xb - xa) {
            inside = !inside;
        }
    }
    inside
}

/// The two steps of the stage on the whole map, as the build will call them: `plan` and `place`, with the ground, the
/// models and the lots as built, and the figures of both.
fn stage(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let inputs = inputs(dir, &project, &data, &frame)?;
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    eprintln!("building the map");
    let stages = Stages {
        small_streets: true,
        water: true,
        keep_surroundings: true,
        ..Stages::NO_PLANTS
    };
    let started = Instant::now();
    let out = generate_with(dir, &project, &tools, stages, &|_| {})?;
    println!("map built in {:.0} s", started.elapsed().as_secs_f64());
    let around = out.surroundings.as_ref().ok_or("no surroundings")?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let models = catalog.models();
    // no building of this map is edited: the figures are those of the rules alone
    let user = UserSites::default();
    let started = Instant::now();
    let plan = plan_of(&inputs, &project, models, &user, cell_m);
    let plan_s = started.elapsed().as_secs_f64();
    let kind_of: BTreeMap<BuildingId, Option<GroupKind>> = {
        let mut kinds: Vec<Option<GroupKind>> = vec![None; inputs.read.sites.len()];
        for group in &plan.groups {
            for &i in &group.members {
                if let Some(slot) = kinds.get_mut(i) {
                    *slot = Some(group.kind);
                }
            }
        }
        inputs
            .read
            .sites
            .iter()
            .enumerate()
            .map(|(i, site)| (site.id, kinds.get(i).copied().flatten()))
            .collect()
    };
    let chosen_by_kind = plan_figures(&plan, &inputs.read, &kind_of);
    let fixed = held_ground(&out.heightmap, around);
    let started = Instant::now();
    let built = place(&PlaceInput {
        plan: &plan,
        sites: &inputs.read,
        models,
        around,
        base: &out.heightmap,
        fixed: &fixed,
        map_m: project.map_size_m(),
        stop: &Stop::NEVER,
    })?;
    let place_s = started.elapsed().as_secs_f64();
    println!("time: plan {plan_s:.3} s, place {place_s:.3} s");
    let by_kind = print_placed(
        &built.buildings,
        &built.dropped,
        &built.earth,
        &kind_of,
        Some(&chosen_by_kind),
    );
    let faults = check_built(&built, around, models, project.map_size_m());
    let mut by_fault: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (_, fault) in &faults {
        let name: &'static str = match fault {
            Fault::Overlap(_) => "overlap with the one before it",
            Fault::On(_) => "on a road, a rail, water or a lot",
            Fault::Ground(_) => "the ground under it",
        };
        *by_fault.entry(name).or_default() += 1;
    }
    println!("check: {} faults, by kind: {by_fault:?}", faults.len());
    compare_with_the_stage(
        dir,
        &project,
        &tools,
        stages,
        &inputs.read.sites,
        &built,
        &by_kind,
    )?;
    Ok(())
}

/// The same map with the building stage on, as the build itself runs it, and every difference of its figures from the
/// ones measured without the stage: `read` is the buildings of OpenStreetMap, `sites` who they are, `by_kind` what
/// stood without it.
fn compare_with_the_stage(
    dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    sites: &[Site],
    built: &BuildingsBuilt,
    by_kind: &BTreeMap<String, usize>,
) -> Result<()> {
    // the same map with the stage on, as the build itself runs it: the figures must be the ones measured here
    let started = Instant::now();
    let on = generate_with(
        dir,
        project,
        tools,
        Stages {
            buildings: true,
            ..stages
        },
        &|_| {},
    )?;
    println!(
        "map built with the building stage on in {:.0} s",
        started.elapsed().as_secs_f64()
    );
    let stage_on = on
        .buildings
        .as_ref()
        .ok_or("the building stage did not run")?;
    let staged_kinds: BTreeMap<BuildingId, Option<GroupKind>> = {
        let mut kinds: Vec<Option<GroupKind>> = vec![None; sites.len()];
        for group in &stage_on.groups {
            for &i in &group.members {
                if let Some(slot) = kinds.get_mut(i) {
                    *slot = Some(group.kind);
                }
            }
        }
        sites
            .iter()
            .enumerate()
            .map(|(i, site)| (site.id, kinds.get(i).copied().flatten()))
            .collect()
    };
    println!("the stage of the build:");
    println!(
        "sites: {} read, {} chosen, {} standing, {} groups by kind: {:?}",
        stage_on.read,
        stage_on.chosen,
        stage_on.buildings.len(),
        stage_on.groups.len(),
        stage_on.group_counts
    );
    let by_kind_on = print_placed(
        &stage_on.buildings,
        &stage_on.dropped,
        &stage_on.earth,
        &staged_kinds,
        None,
    );
    println!(
        "check: {} faults, by kind: {:?}",
        stage_on.faults.len(),
        stage_on
            .faults
            .iter()
            .map(|(_, fault)| match fault {
                Fault::Overlap(_) => "overlap with the one before it",
                Fault::On(_) => "on a road, a rail, water or a lot",
                Fault::Ground(_) => "the ground under it",
            })
            .collect::<Vec<_>>()
    );
    // and every difference, with its cause where one is known
    let mut differs: Vec<String> = Vec::new();
    if by_kind_on != *by_kind {
        differs.push(format!(
            "standing by kind: {by_kind_on:?} by the stage, {by_kind:?} here"
        ));
    }
    if stage_on.buildings.len() != built.buildings.len() {
        differs.push(format!(
            "standing: {} by the stage, {} here",
            stage_on.buildings.len(),
            built.buildings.len()
        ));
    }
    if stage_on.dropped.len() != built.dropped.len() {
        differs.push(format!(
            "dropped: {} by the stage, {} here",
            stage_on.dropped.len(),
            built.dropped.len()
        ));
    }
    if (stage_on.earth.pads, stage_on.earth.worst_m) != (built.earth.pads, built.earth.worst_m) {
        differs.push(format!(
            "earth: {} pads and {:.2} m by the stage, {} and {:.2} m here",
            stage_on.earth.pads, stage_on.earth.worst_m, built.earth.pads, built.earth.worst_m
        ));
    }
    if differs.is_empty() {
        println!("the stage and this measurement agree in everything");
    }
    for what in &differs {
        println!("differs: {what}");
    }
    Ok(())
}

/// What the plan decided of one site, in the shape the figures of this tool print it.
struct Choice<'a> {
    /// The category the plan gave it; `None` where the plan chose it not, which for now is a village or a town.
    wanted: Option<Category>,
    standing: Standing,
    /// The model of rule 5, before the variety.
    first: Option<&'a BuildingModel>,
    /// The model it stands as.
    model: Option<&'a BuildingModel>,
    /// Of a palace.
    parts: Vec<Part<'a>>,
}

/// The decision of the plan for every site, with the model of the variety and the one before it.
fn choices<'a>(
    plan: &'a BuildingPlan<'a>,
    sites: &[Site],
    found: &[Group],
    roles: &[Role],
    set: &ModelSet<'a>,
    seed: u64,
) -> Vec<Choice<'a>> {
    let mut kinds = vec![GroupKind::Single; sites.len()];
    for group in found {
        for &i in &group.members {
            if let Some(slot) = kinds.get_mut(i) {
                *slot = group.kind;
            }
        }
    }
    sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            let kind = kinds.get(i).copied().unwrap_or(GroupKind::Single);
            let Some(chosen) = plan.chosen.get(i).and_then(Option::as_ref) else {
                return Choice {
                    wanted: None,
                    standing: Standing {
                        group: kind,
                        role: roles.get(i).copied().unwrap_or(Role::Main),
                    },
                    first: None,
                    model: None,
                    parts: Vec::new(),
                };
            };
            let standing = Standing {
                group: kind,
                role: chosen.role,
            };
            let (model, parts) = match &chosen.built {
                Some(Built::Model(model)) => (Some(*model), Vec::new()),
                Some(Built::Palace(parts)) => (None, parts.clone()),
                None => (None, Vec::new()),
            };
            Choice {
                wanted: Some(chosen.category),
                standing,
                first: provisional(site, chosen.category, standing, set, seed),
                model,
                parts,
            }
        })
        .collect()
}

/// The longer and the shorter side of a rectangle with these half sides.
fn size((a, b): (f64, f64)) -> (f64, f64) {
    (2.0 * a.max(b), 2.0 * a.min(b))
}

fn file_name(model: &BuildingModel) -> &str {
    model.path.rsplit('\\').next().unwrap_or(&model.path)
}

/// The ten models with the most sites, with their share of all sites that have a model.
fn print_most_used<'a>(title: &str, models: impl Iterator<Item = &'a BuildingModel>) {
    let mut used: BTreeMap<&str, usize> = BTreeMap::new();
    let mut all = 0;
    for model in models {
        *used.entry(file_name(model)).or_default() += 1;
        all += 1;
    }
    let distinct = used.len();
    let mut used: Vec<(&str, usize)> = used.into_iter().collect();
    used.sort_by_key(|&(name, n)| (usize::MAX - n, name));
    println!("most used {title} ({distinct} different models in all):");
    for (name, n) in used.iter().take(10) {
        println!(
            "  {n:5} {:5.1} % {name}",
            100.0 * *n as f64 / f64::from(all)
        );
    }
}

#[expect(
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "a developer tool; every index is one of the sites"
)]
fn models(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let tools = Tools::locate()?;
    let started = Instant::now();
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let catalog_s = started.elapsed().as_secs_f64();
    let inputs = inputs(dir, &project, &data, &frame)?;
    let sites = &inputs.read.sites;
    let found = groups(sites, &project.scale);
    let all_roles = roles(sites, &found, &project.scale);
    let started = Instant::now();
    let set = ModelSet::new(catalog.models());
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let user = UserSites::default();
    let plan = plan_of(&inputs, &project, catalog.models(), &user, cell_m);
    let choices = choices(
        &plan,
        sites,
        &found,
        &all_roles,
        &set,
        project.buildings.seed,
    );
    let choose_s = started.elapsed().as_secs_f64();
    println!(
        "sites: {}; catalogue: {} models ({catalog_s:.3} s); choosing: {choose_s:.3} s",
        sites.len(),
        catalog.models().len()
    );
    // (sites, of those with a neighbour's model, without a model)
    let mut categories: BTreeMap<Category, (usize, usize, usize)> = BTreeMap::new();
    let (mut with, mut fit_first, mut fit, mut enterable, mut changed) = (0, 0, 0, 0, 0);
    let mut models_chosen: BTreeSet<&str> = BTreeSet::new();
    let mut enterable_models: BTreeSet<&str> = BTreeSet::new();
    let mut dwelling_landmarks = 0;
    // the buildings of villages and towns are not chosen yet: they have no category and no model
    let mut unchosen = 0;
    for (site, choice) in sites.iter().zip(&choices) {
        let Some(wanted) = choice.wanted else {
            unchosen += 1;
            continue;
        };
        let entry = categories.entry(wanted).or_default();
        entry.0 += 1;
        if choice.standing.role == Role::Landmark
            && matches!(
                wanted,
                Category::House | Category::Apartment | Category::Barn
            )
        {
            dwelling_landmarks += 1;
        }
        if !choice.parts.is_empty() {
            with += 1;
            continue;
        }
        let (Some(first), Some(model)) = (choice.first, choice.model) else {
            entry.2 += 1;
            continue;
        };
        with += 1;
        entry.1 += usize::from(model.category != wanted);
        fit_first += usize::from(fits(site, first));
        fit += usize::from(fits(site, model));
        changed += usize::from(first.path != model.path);
        models_chosen.insert(&model.path);
        if model.shape.enterable {
            enterable += 1;
            enterable_models.insert(&model.path);
        }
    }
    println!("category: sites, with a neighbour's model, without a model; not chosen: {unchosen}");
    for (wanted, (n, neighbour, none)) in &categories {
        println!("  {wanted:?}: {n}, {neighbour}, {none}");
    }
    println!(
        "with a model {with}, without {}; fit within 0.7 to 1.25: {fit_first} before variety, {fit} after; \
         changed by variety: {changed}",
        sites.len() - with
    );
    println!(
        "can be entered: {enterable} sites; {} of {} models chosen",
        enterable_models.len(),
        models_chosen.len()
    );
    println!("landmarks with a house or barn category: {dwelling_landmarks}");
    print_most_used("before variety", choices.iter().filter_map(|c| c.first));
    print_most_used("after variety", choices.iter().filter_map(|c| c.model));
    print_castles(&data, &frame, sites, &choices);
    println!("examples (site long x short -> model long x short):");
    let mut picks: Vec<usize> = (0..sites.len()).collect();
    picks.sort_by_key(|&i| hash_of(1, &["example", &sites[i].id.object().feature], (0, 0), 0));
    for &i in picks.iter().take(15) {
        let (site, choice) = (&sites[i], &choices[i]);
        let tags: Vec<String> = ["building", "amenity", "shop", "tourism", "building:levels"]
            .iter()
            .filter_map(|&k| Some(format!("{k}={}", site.tags.get(k)?)))
            .collect();
        let (l, w) = size(site.rect.half);
        let chosen = choice.model.map_or_else(
            || "none".to_string(),
            |m| {
                let (a, b) = size(m.shape.rect.half);
                format!("{} {a:.1} x {b:.1}", file_name(m))
            },
        );
        println!(
            "  {} [{}] {:?}/{:?} {:?}: {l:.1} x {w:.1} -> {chosen}",
            site.id.object().feature,
            tags.join(" "),
            choice.standing.group,
            choice.standing.role,
            choice.wanted,
        );
    }
    Ok(())
}

/// Every castle and palace with what it gets.
fn print_castles(data: &OsmData, frame: &MapGeo, sites: &[Site], choices: &[Choice]) {
    println!("castles and palaces (real metres, long x short; parts along/across in map metres):");
    for (site, choice) in sites.iter().zip(choices) {
        let Some(wanted) = choice.wanted else {
            continue;
        };
        if !matches!(wanted, Category::Castle | Category::Palace) {
            continue;
        }
        let tags: Vec<String> = ["name", "building", "historic", "castle_type", "ruins"]
            .iter()
            .filter_map(|&k| Some(format!("{k}={}", site.tags.get(k)?)))
            .collect();
        let (l, w) = size(site.rect.half);
        println!(
            "  {:?} {:?} {l:.0} x {w:.0}, {:.0} m2 [{}]",
            site.id,
            wanted,
            site.area_m2,
            tags.join(" ")
        );
        if let Some(model) = choice.model {
            let (a, b) = size(model.shape.rect.half);
            println!("    {} {a:.1} x {b:.1}", file_name(model));
        }
        for part in &choice.parts {
            let (a, b) = size(part.model.shape.rect.half);
            println!(
                "    {} {a:.2} x {b:.2} at {:.2} / {:.2}, turned {:.1} degrees",
                file_name(part.model),
                part.along,
                part.across,
                part.yaw.to_degrees()
            );
        }
        if let Some(rect) = whole(&choice.parts) {
            let (a, b) = size(rect.half);
            println!("    together {a:.2} x {b:.2}");
        }
        if choice.model.is_none() && choice.parts.is_empty() {
            println!("    no model");
        }
    }
    let inside = inside_castle_areas(data, frame, sites);
    println!(
        "historic=castle areas that are no building: {}; buildings inside them: {}",
        inside.0, inside.1
    );
}

/// The areas with `historic=castle` that are no building themselves, and how many sites have their centre in one.
fn inside_castle_areas(data: &OsmData, frame: &MapGeo, sites: &[Site]) -> (usize, usize) {
    let castle = |tags: &BTreeMap<String, String>| {
        tags.get("historic").is_some_and(|v| v == "castle") && !tags.contains_key("building")
    };
    let ways = |id: i64, inner: bool| {
        data.ways.get(&id).map(|w| RawWay {
            nodes: w.nodes.clone(),
            inner,
        })
    };
    let areas: Vec<Vec<RawWay>> = data
        .ways
        .values()
        .filter(|w| castle(&w.tags))
        .filter_map(|w| ways(w.id, false).map(|w| vec![w]))
        .chain(
            data.relations
                .values()
                .filter(|r| castle(&r.tags))
                .map(|r| {
                    r.members
                        .iter()
                        .filter_map(|m| ways(m.id, m.role == "inner"))
                        .collect()
                }),
        )
        .collect();
    let nodes: BTreeMap<i64, (f64, f64)> = data
        .nodes
        .values()
        .map(|n| (n.id, (n.lat, n.lon)))
        .collect();
    let rings: Vec<Vec<(f64, f64)>> = areas
        .iter()
        .flat_map(|ways| assemble(ways, &nodes).polygons)
        .map(|(outer, _)| {
            outer
                .iter()
                .filter_map(|&(lat, lon)| frame.to_map(lat, lon).ok())
                .collect()
        })
        .collect();
    let holds = |ring: &[(f64, f64)], (x, y): (f64, f64)| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|(a, b)| (a.1 > y) != (b.1 > y))
            .filter(|(a, b)| x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0))
            .count()
            % 2
            == 1
    };
    let inside = sites
        .iter()
        .filter(|s| rings.iter().any(|r| holds(r, s.rect.centre)))
        .count();
    (rings.len(), inside)
}

/// The builds that are compared: without the rule, and with it and the pieces its streets are laid with.
const RUNS: [(&str, Option<StreetPieces>); 4] = [
    ("without", None),
    ("brown", Some(StreetPieces::Brown)),
    ("grey-a", Some(StreetPieces::Grey)),
    ("grey-b", Some(StreetPieces::GreyBrownSideArms)),
];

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

/// The lots by surface, and each lot whose surface differs from the first build's, with its first point.
fn print_lots(outs: &[&Generated]) {
    let by_surface = |out: &&Generated| {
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
    rows(
        "lots by surface",
        &outs.iter().map(by_surface).collect::<Vec<_>>(),
    );
    let Some((off, rest)) = outs.split_first() else {
        return;
    };
    let a = lot_surfaces(off);
    for (on, (name, _)) in rest.iter().zip(RUNS.iter().skip(1)) {
        let b = lot_surfaces(on);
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
        println!("lots whose surface changes, {name}: {changed}");
    }
}

fn findings_by_rule(out: &Generated) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for violation in &out.violations {
        *counts.entry(violation.rule.id().to_string()).or_insert(0) += 1;
    }
    counts
}

/// One row per key of any build. A grey build's number more than [`LOOK_INTO`] above the brown one's is marked.
fn rows(title: &str, columns: &[BTreeMap<String, usize>]) {
    head(title);
    let keys: BTreeSet<&String> = columns.iter().flat_map(BTreeMap::keys).collect();
    for key in keys {
        let line: Vec<usize> = columns
            .iter()
            .map(|c| c.get(key).copied().unwrap_or(0))
            .collect();
        row(key, &line);
    }
    let totals: Vec<usize> = columns.iter().map(|c| c.values().sum()).collect();
    row("total", &totals);
}

fn head(title: &str) {
    let names = RUNS
        .iter()
        .map(|(n, _)| format!(" {n:>9}"))
        .collect::<Vec<_>>()
        .concat();
    println!("\n{title:<40}{names}");
}

fn row(key: &str, line: &[usize]) {
    let numbers = line
        .iter()
        .map(|n| format!(" {n:>9}"))
        .collect::<Vec<_>>()
        .concat();
    let values: Vec<f64> = line.iter().map(|n| *n as f64).collect();
    println!("{key:<40}{numbers}{}", marks(&values));
}

/// The marks of the grey builds (the third and the fourth value) that are too far above the brown one (the second).
fn marks(line: &[f64]) -> String {
    let brown = line.get(1).copied().unwrap_or(0.0);
    line.iter()
        .skip(2)
        .zip(["  A", "  B"])
        .filter(|(n, _)| **n > brown * (1.0 + LOOK_INTO))
        .map(|(_, mark)| mark)
        .collect()
}

/// The pieces of the 7 m road by colour, and the end caps of all roads.
fn piece_colours(out: &Generated) -> BTreeMap<String, usize> {
    let count = |of: &dyn Fn(&str) -> bool| {
        out.objects
            .iter()
            .filter_map(|o| o.model.rsplit_once('\\'))
            .filter(|(_, name)| of(name))
            .count()
    };
    BTreeMap::from([
        (
            "brown 7 m pieces".to_string(),
            count(&|n| n.starts_with("asf3_")),
        ),
        (
            "grey 7 m pieces".to_string(),
            count(&|n| n.starts_with("asf3sakhal_")),
        ),
        ("end caps".to_string(), count(&|n| n.contains("konec"))),
    ])
}

/// Whether the user replaced the bridge whose middle is `at`: its model, one of those that `entries` lists by their
/// index in `objects`, stands there.
fn replaced(at: (f64, f64), objects: &[PlacedObject], entries: &[(usize, u64)]) -> bool {
    // the build puts the model exactly there
    let bits = |p: (f64, f64)| (p.0.to_bits(), p.1.to_bits());
    entries
        .iter()
        .filter_map(|(index, _)| objects.get(*index))
        .any(|o| bits((o.x, o.y)) == bits(at))
}

fn is_replaced(out: &Generated, span: &BuiltSpan) -> bool {
    replaced(span.at, &out.objects, &out.bridge_entries)
}

/// The steps between a deck's ends and the final ground 0.25 m past them, in metres: the worst of the axis and 1.2 m to
/// both sides of it, at the ends that have a road of the first build within 5 m. With their places. A bridge
/// that the user replaced is left out: `out.spans` has the deck it had before.
fn deck_steps(out: &Generated, first: &Generated) -> Vec<(f64, (f64, f64))> {
    let mut steps = Vec::new();
    for span in out.spans.iter().filter(|span| !is_replaced(out, span)) {
        for (p, q, deck) in [
            (span.ports[0], span.ports[1], span.port_decks[0]),
            (span.ports[1], span.ports[0], span.port_decks[1]),
        ] {
            let length = (p.0 - q.0).hypot(p.1 - q.1);
            if length <= 0.0 || !road_near(first, (p.0, p.1)) {
                continue;
            }
            let (ux, uy) = ((p.0 - q.0) / length, (p.1 - q.1) / length);
            let step = [-1.2, 0.0, 1.2]
                .into_iter()
                .map(|across| {
                    let (x, y) = (p.0 + ux * 0.25 - uy * across, p.1 + uy * 0.25 + ux * across);
                    deck - f64::from(out.heightmap.sample(x, y).height)
                })
                .max_by(|a, b| a.abs().total_cmp(&b.abs()))
                .unwrap_or(0.0);
            steps.push((step, (p.0, p.1)));
        }
    }
    steps
}

/// Whether a road that is no bridge passes within 5 m of `at`.
fn road_near(out: &Generated, at: (f64, f64)) -> bool {
    out.features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Road { bridge: false, .. }))
        .flat_map(|f| f.points.iter().zip(f.points.iter().skip(1)))
        .any(|(a, b)| naves_core::flat::segment_distance(at, *a, *b) < 5.0)
}

fn print_decks(outs: &[&Generated]) {
    let Some(first) = outs.first() else {
        return;
    };
    let all: Vec<Vec<(f64, (f64, f64))>> = outs.iter().map(|o| deck_steps(o, first)).collect();
    head("steps at deck ends");
    let count = |o: &&Generated| {
        let replaced = o.spans.iter().filter(|span| is_replaced(o, span));
        replaced.count()
    };
    row(
        "bridges replaced by the user, left out",
        &outs.iter().map(count).collect::<Vec<_>>(),
    );
    row(
        "deck ends with a road",
        &all.iter().map(Vec::len).collect::<Vec<_>>(),
    );
    for limit in [0.15, 0.3, 0.5] {
        let line: Vec<usize> = all
            .iter()
            .map(|s| s.iter().filter(|(d, _)| d.abs() > limit).count())
            .collect();
        row(&format!("step over {limit} m"), &line);
    }
}

/// The stretches with pieces off their line, the furthest first: how many pieces lie more than 4 m off, the largest
/// distance and its place.
fn off_line(out: &Generated) -> Vec<(&str, usize, f64, (f64, f64))> {
    let mut by_stretch: BTreeMap<&str, (usize, f64, (f64, f64))> = BTreeMap::new();
    for piece in out.line_fit.pieces.iter().filter(|p| p.off_m > OFF_LINE_M) {
        let entry = by_stretch
            .entry(piece.stretch.as_str())
            .or_insert((0, 0.0, piece.at));
        entry.0 += 1;
        if piece.off_m > entry.1 {
            entry.1 = piece.off_m;
            entry.2 = piece.at;
        }
    }
    let mut all: Vec<_> = by_stretch
        .into_iter()
        .map(|(id, (count, off, at))| (id, count, off, at))
        .collect();
    all.sort_by(|a, b| b.2.total_cmp(&a.2));
    all
}

/// The pieces off the line of their road and the lines without a road. A piece may lie half a road's width beside the
/// line before the line counts as bare: 5 m for the streets, 3.5 m for the 7 m road.
fn print_line_fit(outs: &[&Generated]) {
    head("pieces and their lines");
    let count = |of: &dyn Fn(&Generated) -> usize| outs.iter().map(|o| of(o)).collect::<Vec<_>>();
    row("straights and arcs", &count(&|o| o.line_fit.pieces.len()));
    for limit in [OFF_LINE_M, 8.0] {
        let title = format!("more than {limit} m off the line");
        row(&title, &count(&|o| o.line_fit.off_by(limit)));
    }
    row(
        "stretches with a piece over 4 m off",
        &count(&|o| off_line(o).len()),
    );
    reals("line without a road, m", outs, 0, &|o| o.line_fit.bare_m());
    let long = |o: &Generated| {
        let parts = o.line_fit.bare.iter().filter(|b| b.length_m > BARE_M);
        parts.map(|b| b.length_m).sum::<f64>()
    };
    reals("  in parts over 10 m, m", outs, 0, &long);
    for (out, (name, _)) in outs.iter().zip(RUNS) {
        println!("\nfurthest off the line, {name}:");
        for (id, count, off, at) in off_line(out).into_iter().take(WORST) {
            println!(
                "  {off:>5.1} m at ({:.0}, {:.0}), {count} pieces, {id}",
                at.0, at.1
            );
        }
        println!("longest lines without a road, {name}:");
        let mut bare: Vec<_> = out.line_fit.bare.iter().collect();
        bare.sort_by(|a, b| b.length_m.total_cmp(&a.length_m));
        for part in bare.into_iter().take(WORST) {
            println!(
                "  {:>5.1} m at ({:.0}, {:.0}), {}",
                part.length_m, part.at.0, part.at.1, part.stretch
            );
        }
    }
}

fn print_table(runs: &[(Generated, f64)]) {
    let outs: Vec<&Generated> = runs.iter().map(|r| &r.0).collect();
    let print = |title: &str, of: &dyn Fn(&Generated) -> BTreeMap<String, usize>| {
        rows(title, &outs.iter().map(|o| of(o)).collect::<Vec<_>>());
    };
    print("junction pieces", &|out| out.junctions.pieces.clone());
    print("crossings without a piece", &|out| {
        BTreeMap::from([
            ("overlays".to_string(), out.junctions.overlays),
            ("joins".to_string(), out.junctions.joins),
        ])
    });
    print("pieces by colour", &piece_colours);
    print("network", &|out| {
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
    });
    print_decks(&outs);
    print_line_fit(&outs);
    head("length by family, km");
    let families: BTreeSet<&String> = outs
        .iter()
        .flat_map(|o| o.stats.km_by_family.keys())
        .collect();
    for family in families {
        reals(family, &outs, 2, &|out| {
            out.stats.km_by_family.get(family).copied().unwrap_or(0.0)
        });
    }
    reals("total", &outs, 2, &|out| {
        out.stats.km_by_family.values().sum()
    });
    print("findings by rule", &findings_by_rule);
    println!();
    reals("not drivable, m", &outs, 0, &|o| o.stats.not_drivable_m);
    reals("paths too steep, m", &outs, 0, &|o| {
        o.stats.paths_too_steep_m
    });
    let times = runs
        .iter()
        .map(|(_, s)| format!(" {s:>9.0}"))
        .collect::<Vec<_>>()
        .concat();
    println!("{:<40}{times}", "time, s");
}

/// One row of numbers with `digits` decimals. The marks go by the numbers as they are, not as they are printed.
fn reals(key: &str, outs: &[&Generated], digits: usize, of: &dyn Fn(&Generated) -> f64) {
    let values: Vec<f64> = outs.iter().map(|out| of(out)).collect();
    let line = values
        .iter()
        .map(|n| format!(" {n:>9.digits$}"))
        .collect::<Vec<_>>()
        .concat();
    println!("{key:<40}{line}{}", marks(&values));
}

fn write_dump(dir: &Path, name: &str, out: &Generated, first: &Generated) -> Result<()> {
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
    // the junction pieces and the end caps
    for o in out.objects.iter().filter(|o| {
        let model = o.model.to_ascii_lowercase();
        model.contains("kr_") || model.contains("konec")
    }) {
        writeln!(
            junctions,
            "{}\t{:.1}\t{:.1}\t{:.0}",
            o.model, o.x, o.y, o.yaw
        )?;
    }
    std::fs::write(dir.join(format!("{name}-junctions.tsv")), junctions)?;
    let mut decks = String::new();
    for (step, at) in deck_steps(out, first) {
        writeln!(decks, "{step:.3}\t{:.1}\t{:.1}", at.0, at.1)?;
    }
    std::fs::write(dir.join(format!("{name}-decks.tsv")), decks)?;
    let mut off = String::new();
    for p in &out.line_fit.pieces {
        writeln!(
            off,
            "{:.2}\t{:.1}\t{:.1}\t{}",
            p.off_m, p.at.0, p.at.1, p.stretch
        )?;
    }
    std::fs::write(dir.join(format!("{name}-offline.tsv")), off)?;
    let mut bare = String::new();
    for b in &out.line_fit.bare {
        writeln!(
            bare,
            "{:.1}\t{:.1}\t{:.1}\t{}",
            b.length_m, b.at.0, b.at.1, b.stretch
        )?;
    }
    std::fs::write(dir.join(format!("{name}-bare.tsv")), bare)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_build_more_than_5_percent_above_the_brown_one_is_marked() {
        // the first value is the build without small streets, which counts for nothing
        assert_eq!(marks(&[1.0, 100.0, 105.0, 105.1]), "  B");
        assert_eq!(marks(&[1.0, 12.7, 14.3, 14.3]), "  A  B");
        assert_eq!(marks(&[900.0, 100.0, 99.0, 0.0]), "");
        // as they are, not as they are printed: both are 0 m
        assert_eq!(marks(&[0.0, 0.1, 0.4, 0.1]), "  A");
        assert_eq!(marks(&[0.0, 0.0, 0.0, 1.0]), "  B");
    }

    #[test]
    fn a_bridge_is_replaced_where_the_model_of_an_entry_stands() {
        let object = |x: f64| PlacedObject {
            id: None,
            model: "m".to_string(),
            x,
            y: 5.0,
            yaw: 0.0,
            scale: 1.0,
        };
        let objects = [object(1.0), object(2.0), object(3.0)];
        let entries = [(1, 7)];
        assert!(replaced((2.0, 5.0), &objects, &entries));
        assert!(!replaced((2.0, 6.0), &objects, &entries));
        // something else stands there
        assert!(!replaced((3.0, 5.0), &objects, &entries));
    }
}
