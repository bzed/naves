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
//! `place` builds the project (with the small streets and the water) and places the farms and single buildings as the
//! build will (design 6.7): the roads, rails, water, lots and placed models as obstacles, each group spread where the
//! ground takes it, then given its height and taken. It prints by kind of group who stays at their place, how far the
//! others move, who is dropped and why, what overlaps (nothing must) and the time. Nothing is written to the project.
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

use naves_core::buildings::network::{
    Extent, RoadChanges, Served, apply, at_lots, driveways, exempt, farm_roads, grey_roads,
    service_roads, street_classes,
};
use naves_core::buildings::{
    Build, BuildingId, BuildingModel, Built, Category, Ground, Group, GroupItem, GroupKind, Item,
    MOVE_MAX_LANDMARK_M, MOVE_MAX_M, ModelSet, NoHeight, NoPlace, Obstacle, Part, Placed, Role,
    Seat, Shape, Site, Space, Standing, best_yaw, category, check, fits, footprint, groups,
    held_ground, palace, palace_places, palace_shape, place_group, provisional, read_sites, roles,
    shorter, smaller, touching, vary, whole, worth, zero_at,
};
use naves_core::catalog::{Family, LineKind, RoadLook};
use naves_core::dem::Dem;
use naves_core::edits::apply::apply_way_edits;
use naves_core::edits::ways::WayEdits;
use naves_core::features::{Feature, FeatureKind, road_features, small_streets};
use naves_core::fill::rng::hash_of;
use naves_core::flat::{Point, Rect, overlap_area, push, segment_distance};
use naves_core::heightmap::{Heightmap, MapGeo, build_heightmap};
use naves_core::lot::areas;
use naves_core::netclean::components;
use naves_core::objects::PlacedObject;
use naves_core::osm::{RawWay, assemble, land_from, ways_from};
use naves_core::osmcopy::project_data;
use naves_core::project::Project;
use naves_core::rail::point_along;
use naves_core::roadnet::{RoadGraph, build_graph, chains, polyline_length, split_rails};
use naves_core::surface::SurfaceClass;
use naves_core::surround::Surroundings;
use naves_export::building_catalog::BuildingCatalog;
use naves_export::generate::{BuiltSpan, Generated, Stages, StreetPieces, generate_with};
use naves_export::tools::Tools;
use naves_formats::osm::OsmData;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: building-check streets <project dir> [dump dir] | colours <project dir> | follow <project dir> [dump dir] | sites <project dir> | models <project dir> | heights <project dir> | place <project dir>";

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
        return place(Path::new(&dir));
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
fn heights(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let tools = Tools::locate()?;
    let dem_files: Vec<_> = project.sources.dem.iter().map(|p| dir.join(p)).collect();
    let map = build_heightmap(&project, &Dem::open(&dem_files)?)?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let read = read_sites(&data, &frame, &project.scale);
    let sites = &read.sites;
    let found = groups(sites, &project.scale);
    let all_roles = roles(sites, &found, &project.scale);
    let set = ModelSet::new(catalog.models());
    let choices = choose(sites, &found, &all_roles, &project, &set);
    let ground = Ground::new(&map, &vec![false; map.h.len()]);
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let (mut seconds, mut tried) = (0.0, 0_u32);
    let (mut unshaped, mut shaped, mut faults) = (Vec::new(), Vec::new(), 0_usize);
    // (vertices changed, cubic metres cut and filled, building) of each shaped one
    let mut wide: Vec<(usize, f64, BuildingId)> = Vec::new();
    for (site, choice) in sites.iter().zip(&choices) {
        if choice.standing.role != Role::Main {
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

/// Roads further than this do not say which way a building faces.
const FACE_ROAD_M: f64 = 60.0;
/// A building moved less than this is at its place.
const AT_PLACE_M: f64 = 0.5;

/// The unit way from `from` to the nearest point of a road as built, within [`FACE_ROAD_M`].
#[expect(clippy::indexing_slicing, reason = "a developer tool; windows of two")]
fn way_to_road(around: &Surroundings, from: Point) -> Option<Point> {
    let mut best: Option<(f64, Point)> = None;
    for line in around
        .lines
        .iter()
        .filter(|l| l.kind == naves_core::surround::LineKind::Road)
    {
        for w in line.built.iter().flat_map(|run| run.windows(2)) {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 {
                (((from.0 - w[0].0) * dx + (from.1 - w[0].1) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let on = (w[0].0 + t * dx, w[0].1 + t * dy);
            let d = (on.0 - from.0).hypot(on.1 - from.1);
            if d < FACE_ROAD_M && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, (on.0 - from.0, on.1 - from.1)));
            }
        }
    }
    best.map(|b| b.1)
}

/// One building to place: its models and how it stands.
struct Body<'a> {
    models: Vec<Part<'a>>,
    yaw: f64,
    /// Its models as they stand, for one place of the middle.
    single: Option<&'a BuildingModel>,
    landmark: bool,
}

impl<'a> Body<'a> {
    fn placed(&self, centre: Point) -> Vec<Placed<'a>> {
        match self.single {
            Some(model) => vec![Placed {
                model,
                at: zero_at(&model.shape, centre, self.yaw),
                yaw: self.yaw,
            }],
            None => palace_places(&self.models, centre, self.yaw)
                .into_iter()
                .zip(&self.models)
                .map(|((at, yaw), part)| Placed {
                    model: part.model,
                    at,
                    yaw,
                })
                .collect(),
        }
    }

    fn max_move(&self) -> f64 {
        if self.landmark {
            MOVE_MAX_LANDMARK_M
        } else {
            MOVE_MAX_M
        }
    }
}

/// What became of the buildings of one row of the table.
#[derive(Default)]
struct Placing {
    all: usize,
    without: usize,
    /// How far each placed one moved.
    moved: Vec<f64>,
    no_room: BTreeMap<&'static str, usize>,
    no_standing: usize,
    after_neighbours: usize,
}

impl Placing {
    fn line(&mut self) -> String {
        self.moved.sort_by(f64::total_cmp);
        let moved: Vec<f64> = self
            .moved
            .iter()
            .copied()
            .filter(|m| *m >= AT_PLACE_M)
            .collect();
        let at = |v: &[f64], share: usize| {
            v.get(v.len().saturating_sub(1) * share / 100)
                .copied()
                .unwrap_or(0.0)
        };
        let kept = self.moved.len();
        let dropped: usize = self.no_room.values().sum();
        format!(
            "{} buildings, kept {kept} ({:.0} %), at place {}, moved {} (median {:.1}, 90 % {:.1}, max {:.1} m), \
             no model {}, dropped: no room {dropped} {:?}, no ground {}, after neighbours {}",
            self.all,
            100.0 * kept as f64 / self.all.max(1) as f64,
            kept - moved.len(),
            moved.len(),
            at(&moved, 50),
            at(&moved, 90),
            at(&moved, 100),
            self.without,
            self.no_room,
            self.no_standing,
            self.after_neighbours,
        )
    }
}

/// What stands in the way of the items at their wishes, one item counted in each row that is true for it.
#[derive(Default)]
struct Wishes {
    all: usize,
    map_free: usize,
    /// Free of the map and of the other wishes of the group.
    free: usize,
    ground_free: usize,
    ground_held: usize,
    /// Of those refused on held ground: fixed, too much earth.
    fixed: usize,
    too_much: usize,
    /// Free of everything, the ground too.
    all_free: usize,
}

impl Wishes {
    fn add(
        &mut self,
        bodies: &[Body],
        items: &[Item],
        space: &Space,
        held: &Ground,
        open: &Ground,
    ) {
        for (i, (body, item)) in bodies.iter().zip(items).enumerate() {
            let parts = body.placed(item.wish.centre);
            let map_free = space
                .conflicts(&item.wish, item.row_house)
                .iter()
                .all(|c| c.0 <= 0.3);
            let free = map_free
                && items.iter().enumerate().all(|(j, other)| {
                    let gap = if item.row_house && other.row_house {
                        0.0
                    } else {
                        4.0
                    };
                    i == j || push(&item.wish, &other.wish, gap).is_none_or(|p| p.0 <= 0.3)
                });
            let at_held = held.seat(&parts, body.max_move()).map(|_| ());
            self.all += 1;
            self.map_free += usize::from(map_free);
            self.free += usize::from(free);
            self.ground_free += usize::from(open.seat(&parts, body.max_move()).is_ok());
            self.ground_held += usize::from(at_held.is_ok());
            self.fixed += usize::from(at_held == Err(NoHeight::Fixed));
            self.too_much += usize::from(at_held == Err(NoHeight::TooMuchEarth));
            self.all_free += usize::from(free && at_held.is_ok());
        }
    }

    fn print(&self) {
        println!(
            "at the wish, of {}: free of the map {}, of the map and the own group {}; the ground takes it with nothing \
             held {}, with roads, water and lots held {} (refused: {} held ground in the way, {} too much earth); free of \
             all {}",
            self.all,
            self.map_free,
            self.free,
            self.ground_free,
            self.ground_held,
            self.fixed,
            self.too_much,
            self.all_free
        );
    }
}

/// Why there is no room at a wish: what of the map is too near, else only the others.
fn why_no_room(space: &Space, wish: &Rect, row: bool) -> &'static str {
    let found = space.blockers(wish, row);
    let off = wish.corners().iter().any(|c| c.0 < 0.0 || c.1 < 0.0);
    for (kind, name) in [
        (Obstacle::MainRoad, "main road"),
        (Obstacle::SmallRoad, "road"),
        (Obstacle::Water, "water"),
        (Obstacle::RailBed, "rail"),
        (Obstacle::Lot, "lot"),
        (Obstacle::PlacedModel, "placed model"),
        (Obstacle::Building, "earlier group"),
        (Obstacle::Entrance, "earlier door"),
    ] {
        if found.contains(&kind) {
            return name;
        }
    }
    if off { "map edge" } else { "own group only" }
}

/// The steps of the Task 12 table a run makes: 4 without other models, 5 with them. From `NAVES_BUILDING_STEP`, a
/// list like `4,5` (the default). Any other step is from the report of Task 12b: its code is not in this build.
fn steps() -> Vec<u32> {
    std::env::var("NAVES_BUILDING_STEP")
        .unwrap_or_else(|_| "4,5".to_string())
        .split(',')
        .filter_map(|said| said.trim().parse::<u32>().ok())
        .collect()
}

/// One building of a group, before it is turned: the turn is settled at its wish, with the groups before it.
struct Candidate<'a> {
    site: usize,
    /// The real building as it stands.
    wall: Rect,
    /// The middle of the real building.
    centre: Point,
    /// The unit ways from it to the road and to the yard.
    to_road: Option<Point>,
    yard: Option<Point>,
    /// Its outline and size.
    shape: Shape,
    /// The model, or the parts of the palace, it is tried with first.
    built: Built<'a>,
    /// Its models as they stand in it, for one place of the middle.
    models: Vec<Part<'a>>,
    /// The one model of a house; None for a palace.
    single: Option<&'a BuildingModel>,
    /// For the wishes: whether it is a landmark.
    landmark: bool,
    /// The most the ground may be moved for it.
    max_move_m: f64,
    /// Whether it is a row house.
    row_house: bool,
    /// How important it is.
    worth: f64,
}

/// One group of buildings, in the order the plan places them.
struct Prepared<'a> {
    kind: String,
    buildings: Vec<Candidate<'a>>,
}

/// What a step counts of one kind and part of building.
#[derive(Default)]
struct Numbers {
    /// How far each placed one moved.
    moved: Vec<f64>,
    no_room: BTreeMap<&'static str, usize>,
    no_standing: usize,
    /// How many of those that stand got another model than the one chosen.
    another: usize,
}

/// Whether the building is an outbuilding of its group.
fn part_of(roles: &[Role], site: usize) -> &'static str {
    if roles.get(site) == Some(&Role::Outbuilding) {
        "outbuilding"
    } else {
        "main"
    }
}

/// What road is beside the wish of a building: the first of these that is too near, else none.
fn road_beside(space: &Space, wish: &Rect, row: bool) -> &'static str {
    let found = space.blockers(wish, row);
    for (kind, name) in [
        (Obstacle::MainRoad, "main road"),
        (Obstacle::SmallRoad, "road"),
        (Obstacle::RailBed, "rail"),
        (Obstacle::Water, "water"),
        (Obstacle::Lot, "lot"),
        (Obstacle::PlacedModel, "a placed model"),
    ] {
        if found.contains(&kind) {
            return name;
        }
    }
    "none"
}

#[expect(
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "a developer tool; every index is one of the sites"
)]
fn place(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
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
    let map = &out.heightmap;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let read = read_sites(&data, &frame, &project.scale);
    let sites = &read.sites;
    let found = groups(sites, &project.scale);
    let all_roles = roles(sites, &found, &project.scale);
    let set = ModelSet::new(catalog.models());
    let choices = choose(sites, &found, &all_roles, &project, &set);
    let held = Ground::new(map, &held_ground(map, around));
    let open = Ground::new(map, &vec![false; map.h.len()]);
    let started = Instant::now();
    // the space as it is before any group, a copy of it for every step
    let start_space = Space::new(around, project.map_size_m());
    println!(
        "{} shapes, {} lines; space in {:.3} s",
        around.kept.len(),
        around.lines.len(),
        started.elapsed().as_secs_f64()
    );
    let mut order: Vec<&Group> = found
        .iter()
        .filter(|g| matches!(g.kind, GroupKind::Farm | GroupKind::Single))
        .collect();
    order.sort_by_key(|g| g.members.iter().map(|&i| sites[i].id).min());
    let mut prepared: Vec<Prepared> = Vec::new();
    // of each kind and part of building: how many there are, and how many have no model
    let mut counts: BTreeMap<(String, &'static str), (usize, usize)> = BTreeMap::new();
    let mut items_all = 0_usize;
    for group in order {
        let kind = format!("{:?}", group.kind);
        let mut members = group.members.clone();
        members.sort_by_key(|&i| sites[i].id);
        let middle = {
            let n = members.len() as f64;
            let sum = members.iter().fold((0.0, 0.0), |s, &i| {
                (s.0 + sites[i].rect.centre.0, s.1 + sites[i].rect.centre.1)
            });
            (sum.0 / n, sum.1 / n)
        };
        let mut buildings = Vec::new();
        for &i in &members {
            let choice = &choices[i];
            let site = &sites[i];
            let part = part_of(&all_roles, i);
            let count = counts.entry((kind.clone(), part)).or_default();
            count.0 += 1;
            let (shape, single, built) = match (choice.model, palace_shape(&choice.parts)) {
                (_, Some(shape)) => (shape, None, Built::Palace(choice.parts.clone())),
                (Some(model), None) => (model.shape.clone(), Some(model), Built::Model(model)),
                (None, None) => {
                    count.1 += 1;
                    continue;
                }
            };
            let centre = site.rect.centre;
            let landmark = all_roles[i] == Role::Landmark;
            let farm_house = group.kind == GroupKind::Farm && choice.wanted == Category::House;
            buildings.push(Candidate {
                site: i,
                wall: site.rect,
                centre,
                to_road: way_to_road(around, centre),
                yard: (group.kind == GroupKind::Farm)
                    .then_some((middle.0 - centre.0, middle.1 - centre.1))
                    .filter(|v| v.0.hypot(v.1) > 1.0),
                shape,
                built,
                models: choice.parts.clone(),
                single,
                landmark,
                max_move_m: if landmark {
                    MOVE_MAX_LANDMARK_M
                } else {
                    MOVE_MAX_M
                },
                row_house: choice.wanted == Category::RowHouse,
                worth: worth(site.area_m2, landmark, farm_house),
            });
        }
        items_all += buildings.len();
        prepared.push(Prepared { kind, buildings });
    }
    println!("items {items_all}");
    let no_models = ModelSet::new(&[]);
    let mut wishes = Wishes::default();
    for (n, step) in steps().iter().copied().enumerate() {
        if !matches!(step, 4 | 5) {
            println!(
                "step {step}: its figures are in the report of Task 12b, its code is not in this build"
            );
            continue;
        }
        run_step(
            step,
            &prepared,
            &counts,
            // the wishes are of the ground and the space before any group: measured in the first step
            (n == 0).then_some(&mut wishes),
            &Step {
                space: &start_space,
                ground: &held,
                open: &open,
                set: &set,
                no_models: &no_models,
                roles: &all_roles,
            },
        );
    }
    Ok(())
}

/// What a step of the placement needs of the run.
struct Step<'s, 'm> {
    /// The space, and the ground, as they are before the groups.
    space: &'s Space,
    ground: &'s Ground<'m>,
    /// The same ground with nothing held: what it takes with nothing in the way.
    open: &'s Ground<'m>,
    /// The models a building may be stepped down to.
    set: &'s ModelSet<'m>,
    /// No model at all: a building keeps the one it was chosen with.
    no_models: &'s ModelSet<'m>,
    /// The part each site plays in its group.
    roles: &'s [Role],
}

/// Places all groups once, in the order of the plan, and prints the table of Task 12 for this step.
#[expect(
    clippy::too_many_lines,
    clippy::indexing_slicing,
    reason = "a developer tool; every index is one of the buildings placed"
)]
fn run_step<'s, 'm>(
    step: u32,
    prepared: &[Prepared<'m>],
    counts: &BTreeMap<(String, &'static str), (usize, usize)>,
    mut wishes: Option<&mut Wishes>,
    step_over: &Step<'s, 'm>,
) {
    println!("--- step {step} ---");
    let mut wishes = wishes.take();
    let mut ground = step_over.ground.clone();
    let mut space = step_over.space.clone();
    let mut numbers: BTreeMap<(String, &'static str), Numbers> = BTreeMap::new();
    let mut groups_kept: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let (mut crossed, mut on_something, mut another) = (0_usize, 0_usize, 0_usize);
    // of the buildings another model stands for, and of the models chosen first for them, the share of the real area
    let mut stood_share: Vec<f64> = Vec::new();
    let mut chosen_share: Vec<f64> = Vec::new();
    let mut stood_plain: Vec<f64> = Vec::new();
    let mut landmark_steps = 0_usize;
    let (mut passed_over, mut no_allowed, mut free_wall) = (0_usize, 0_usize, 0_usize);
    let (mut refused_fixed, mut refused_earth, mut refused_there, mut refused_open) =
        (0_usize, 0_usize, 0_usize, 0_usize);
    let mut refused_by: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut taken: Vec<(Rect, bool)> = Vec::new();
    let mut seated: Vec<(Vec<Placed<'m>>, Seat)> = Vec::new();
    let mut face_s = 0.0;
    let started = Instant::now();
    for prep in prepared {
        // its buildings as they stand now: turned at their wish, with the groups before them placed
        let (mut group, mut items, mut bodies) = (Vec::new(), Vec::new(), Vec::new());
        for building in &prep.buildings {
            let began = Instant::now();
            let yaw = best_yaw(
                &building.shape,
                building.centre,
                &building.wall,
                building.to_road,
                building.yard,
                &space,
            );
            face_s += began.elapsed().as_secs_f64();
            let item = Item {
                site: building.site,
                wish: footprint(&building.shape, building.centre, yaw),
                reach_m: 30.0,
                worth: building.worth,
                row_house: building.row_house,
            };
            items.push(item);
            bodies.push(Body {
                models: building.models.clone(),
                yaw,
                single: building.single,
                landmark: building.landmark,
            });
            group.push(GroupItem {
                item,
                wall: building.wall,
                road: building.to_road,
                yard: building.yard,
                built: building.built.clone(),
                max_move_m: building.max_move_m,
                landmark: building.landmark,
                yaw,
            });
        }
        if let Some(wishes) = wishes.as_mut() {
            wishes.add(&bodies, &items, &space, step_over.ground, step_over.open);
        }
        let models = if step >= 5 {
            step_over.set
        } else {
            step_over.no_models
        };
        let built = place_group(&group, &mut space, &mut ground, models);
        let mut kept = 0_usize;
        for (building, what) in group.iter().zip(&built) {
            let part = part_of(step_over.roles, building.item.site);
            let count = numbers.entry((prep.kind.clone(), part)).or_default();
            if step >= 5
                && let Built::Model(first) = &building.built
            {
                // what the rule of Ruling 63 would have let it stand as, and whether any of it was outside
                let stepped = steps_of(first, step_over.set);
                let inside: Vec<bool> = stepped
                    .iter()
                    .map(|m| may_stand_as(m, &building.wall, building.landmark))
                    .collect();
                if inside.iter().any(|ok| !ok) {
                    passed_over += 1;
                }
                if !stepped.is_empty()
                    && inside.iter().all(|ok| !ok)
                    && matches!(what, Build::Dropped(_))
                {
                    no_allowed += 1;
                }
                if let (Build::Stands { standing, .. }, Some(shape)) = (what, standing_shape(what))
                    && standing.path() != building.built.path()
                {
                    // a real building without a size leaves the model free (Ruling 63), and its share means nothing
                    let (wall_long, wall_short) = size(building.wall.half);
                    free_wall += usize::from(!(wall_long > 0.0 && wall_short > 0.0));
                    let real = area_m2(&building.wall);
                    let (stood, chose) = (area_m2(&shape.rect), area_m2(&first.shape.rect));
                    if real > 0.0 && stood > 0.0 && chose > 0.0 {
                        stood_share.push(stood / real);
                        chosen_share.push(chose / real);
                        if building.landmark {
                            landmark_steps += 1;
                        } else {
                            stood_plain.push(stood / real);
                        }
                    }
                }
            }
            match what {
                Build::Stands {
                    standing,
                    centre,
                    yaw,
                    seat,
                } => {
                    kept += 1;
                    if let Some(shape) = standing.shape() {
                        let rect = footprint(&shape, *centre, *yaw);
                        crossed += usize::from(
                            step_over
                                .space
                                .crosses_road(building.item.wish.centre, *centre),
                        );
                        on_something += usize::from(
                            step_over
                                .space
                                .conflicts(&rect, building.item.row_house)
                                .iter()
                                .any(|c| c.0 > 0.3),
                        );
                        taken.push((rect, building.item.row_house));
                    }
                    seated.push((standing.placed(*centre, *yaw), seat.clone()));
                    if standing.path() != building.built.path() {
                        count.another += 1;
                        another += 1;
                    }
                    count.moved.push(
                        (centre.0 - building.item.wish.centre.0)
                            .hypot(centre.1 - building.item.wish.centre.1),
                    );
                }
                Build::Dropped(why) => {
                    match why {
                        NoPlace::Room => {
                            let by = why_no_room(
                                step_over.space,
                                &building.item.wish,
                                building.item.row_house,
                            );
                            *count.no_room.entry(by).or_default() += 1;
                        }
                        NoPlace::Ground => {
                            count.no_standing += 1;
                            if step >= 5 {
                                // at its wish, the place nearest the wish of the rings, on the ground before the groups
                                let parts = building
                                    .built
                                    .placed(building.item.wish.centre, building.yaw);
                                match step_over.ground.seat(&parts, building.max_move_m) {
                                    Err(NoHeight::Fixed) => refused_fixed += 1,
                                    Err(NoHeight::TooMuchEarth) => refused_earth += 1,
                                    _ => refused_there += 1,
                                }
                                refused_open += usize::from(
                                    step_over.open.seat(&parts, building.max_move_m).is_ok(),
                                );
                            }
                        }
                    }
                    *refused_by
                        .entry(road_beside(
                            step_over.space,
                            &building.item.wish,
                            building.item.row_house,
                        ))
                        .or_default() += 1;
                }
            }
        }
        let of = groups_kept.entry(prep.kind.clone()).or_default();
        of.0 += 1;
        of.1 += usize::from(kept * 5 >= group.len() * 4);
    }
    let place_s = started.elapsed().as_secs_f64();
    let (finished, earth) = ground.finish();
    let mut faults = 0;
    for (placed, seat) in &seated {
        faults += usize::from(check(&finished, placed, seat.zero_m).is_some());
    }
    let mut overlaps = 0;
    for (i, (a, _)) in taken.iter().enumerate() {
        overlaps += taken[i + 1..]
            .iter()
            .filter(|(b, _)| overlap_area(a, b) > 0.01)
            .count();
    }
    if let Some(wishes) = wishes.as_mut() {
        wishes.print();
    }
    let mut sum: BTreeMap<String, Placing> = BTreeMap::new();
    for ((kind, part), &(all, without)) in counts {
        let mut tally = Placing {
            all,
            without,
            ..Placing::default()
        };
        if let Some(count) = numbers.get(&(kind.clone(), part)) {
            tally.moved.clone_from(&count.moved);
            tally.no_room.clone_from(&count.no_room);
            tally.no_standing = count.no_standing;
        }
        println!("{kind}, {part}: {}", tally.line());
        for key in [kind.clone(), "all".to_string()] {
            let total = sum.entry(key).or_default();
            total.all += tally.all;
            total.without += tally.without;
            total.moved.extend(&tally.moved);
            for (why, n) in &tally.no_room {
                *total.no_room.entry(*why).or_default() += n;
            }
            total.no_standing += tally.no_standing;
        }
    }
    for (kind, mut tally) in sum {
        println!("{kind}: {}", tally.line());
    }
    println!(
        "groups that keep at least 80 % of their buildings (groups, of those): {groups_kept:?}"
    );
    println!(
        "overlaps: {overlaps}; on a road, rail, water or lot: {on_something}; crossed a road: {crossed}; \
         ground faults: {faults}"
    );
    println!(
        "pads {}, cut {:.0} m3, fill {:.0} m3, worst {:.2} m",
        earth.pads, earth.cut_m3, earth.fill_m3, earth.worst_m
    );
    let mut room = 0;
    let mut no_ground = 0;
    for count in numbers.values() {
        room += count.no_room.values().sum::<usize>();
        no_ground += count.no_standing;
    }
    println!(
        "another model {another}; the road beside a refused one {refused_by:?}; refused for room {room}, \
         for ground {no_ground}; facing {face_s:.3} s, place {place_s:.3} s"
    );
    if step >= 5 {
        shares(
            "another model stands, its area as a share of the real building's",
            &mut stood_share,
        );
        shares(
            "the model chosen first, its area as a share of the real building's",
            &mut chosen_share,
        );
        println!(
            "of those with a real building of no size, whose model is free: {free_wall}; of the others, \
             {landmark_steps} are landmarks, which only the upper limit holds"
        );
        shares(
            "and without the landmarks, its area as a share of the real building's",
            &mut stood_plain,
        );
        println!(
            "a model passed over for its size {passed_over}; dropped because no model was left within the \
             limits {no_allowed}"
        );
        println!(
            "refused for ground, at its wish on the ground before the groups: fixed {refused_fixed}, too much \
             earth {refused_earth}, would stand there {refused_there}, would stand with nothing held {refused_open}"
        );
    }
}

/// The shape of what stands, if anything does.
fn standing_shape(build: &Build<'_>) -> Option<Shape> {
    match build {
        Build::Stands { standing, .. } => standing.shape(),
        Build::Dropped(_) => None,
    }
}

/// The area of a rectangle, in square metres.
fn area_m2(rect: &Rect) -> f64 {
    4.0 * rect.half.0 * rect.half.1
}

/// The models `place_group` would step a building to, in order, from the one chosen first (design 6.7).
fn steps_of<'a>(first: &'a BuildingModel, set: &ModelSet<'a>) -> Vec<&'a BuildingModel> {
    let mut found: Vec<&'a BuildingModel> = Vec::new();
    let mut current = first;
    for _ in 0..8 {
        let Some(next) = shorter(current, set).or_else(|| smaller(current, set)) else {
            break;
        };
        if found.iter().any(|m| m.path == next.path) {
            break;
        }
        found.push(next);
        current = next;
    }
    found
}

/// Whether a stepped model may stand for the real building `wall`, as `place_group` checks it (design 6.5, Ruling
/// 63): each side at most 1.25 times and, unless it is a landmark, at least 0.5 times the real one, long with long.
fn may_stand_as(model: &BuildingModel, wall: &Rect, landmark: bool) -> bool {
    let (real_long, real_short) = size(wall.half);
    if !(real_long > 0.0 && real_short > 0.0) {
        return true;
    }
    let (long, short) = size(model.shape.rect.half);
    let within = |side: f64, real: f64| {
        side <= 1.25 * real + 1e-9 && (landmark || side >= 0.5 * real - 1e-9)
    };
    within(long, real_long) && within(short, real_short)
}

/// The shares of `v`, sorted, in the words of the report: 10 %, median, 90 %, min and max.
fn shares(title: &str, v: &mut [f64]) {
    v.sort_by(f64::total_cmp);
    let at = |share: usize| {
        v.get(v.len().saturating_sub(1) * share / 100)
            .copied()
            .unwrap_or(0.0)
    };
    println!(
        "{title}: {} buildings, 10 % {:.2}, median {:.2}, 90 % {:.2}, min {:.2}, max {:.2}",
        v.len(),
        at(10),
        at(50),
        at(90),
        v.first().copied().unwrap_or(0.0),
        v.last().copied().unwrap_or(0.0),
    );
}

/// What [`choose`] found for one site.
struct Choice<'a> {
    wanted: Category,
    standing: Standing,
    first: Option<&'a BuildingModel>,
    model: Option<&'a BuildingModel>,
    /// Of a palace.
    parts: Vec<Part<'a>>,
}

/// The category and the models of every site; all count as chosen.
#[expect(
    clippy::indexing_slicing,
    reason = "every index is one of the sites, and every list is as long as they are"
)]
fn choose<'a>(
    sites: &[Site],
    found: &[Group],
    all_roles: &[Role],
    project: &Project,
    set: &ModelSet<'a>,
) -> Vec<Choice<'a>> {
    let seed = project.buildings.seed;
    let touches = touching(sites, found, all_roles, &project.scale);
    let mut standing = vec![
        Standing {
            group: GroupKind::Single,
            role: Role::Main
        };
        sites.len()
    ];
    // The dwelling of a farm, or of the farmyards of a village or a lone place: the largest main building that the
    // flag makes a house, so never one with a deciding tag. Nearest to the road is not asked, as there are no roads
    // here.
    let mut first_on_farm = vec![false; sites.len()];
    for group in found {
        for &i in &group.members {
            standing[i] = Standing {
                group: group.kind,
                role: all_roles[i],
            };
        }
        let largest = group
            .members
            .iter()
            .filter(|&&i| {
                let of = |first| category(&sites[i], group.kind, Role::Main, first, false);
                all_roles[i] == Role::Main && of(true) != of(false)
            })
            .max_by(|&&a, &&b| {
                sites[a]
                    .area_m2
                    .total_cmp(&sites[b].area_m2)
                    .then(b.cmp(&a))
            });
        if group.kind != GroupKind::Town
            && let Some(&i) = largest
        {
            first_on_farm[i] = true;
        }
    }
    let mut choices: Vec<Choice<'a>> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            let at = standing[i];
            let wanted = category(site, at.group, at.role, first_on_farm[i], touches[i]);
            let first = provisional(site, wanted, at, set, seed);
            let parts = if wanted == Category::Palace {
                palace(site, &project.scale, set)
            } else {
                Vec::new()
            };
            Choice {
                wanted,
                standing: at,
                first,
                model: first,
                parts,
            }
        })
        .collect();
    let chosen: Vec<(usize, &BuildingModel)> = choices
        .iter()
        .enumerate()
        .filter_map(|(i, c)| Some((i, c.first?)))
        .collect();
    let varied = vary(&chosen, sites, &standing, set, seed, &mut |_, _, _| true);
    for (&(i, _), model) in chosen.iter().zip(varied) {
        choices[i].model = Some(model);
    }
    choices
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
    reason = "every index is one of the sites, and every list is as long as they are"
)]
fn models(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let tools = Tools::locate()?;
    let started = Instant::now();
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let catalog_s = started.elapsed().as_secs_f64();
    let read = read_sites(&data, &frame, &project.scale);
    let sites = &read.sites;
    let found = groups(sites, &project.scale);
    let all_roles = roles(sites, &found, &project.scale);
    let started = Instant::now();
    let set = ModelSet::new(catalog.models());
    let choices = choose(sites, &found, &all_roles, &project, &set);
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
    for (site, choice) in sites.iter().zip(&choices) {
        let entry = categories.entry(choice.wanted).or_default();
        entry.0 += 1;
        if choice.standing.role == Role::Landmark
            && matches!(
                choice.wanted,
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
        entry.1 += usize::from(model.category != choice.wanted);
        fit_first += usize::from(fits(site, first));
        fit += usize::from(fits(site, model));
        changed += usize::from(first.path != model.path);
        models_chosen.insert(&model.path);
        if model.shape.enterable {
            enterable += 1;
            enterable_models.insert(&model.path);
        }
    }
    println!("category: sites, with a neighbour's model, without a model");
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
        if !matches!(choice.wanted, Category::Castle | Category::Palace) {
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
            choice.wanted,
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
