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
//! `cargo run --release -p naves-export --example building-check groups <project dir>`
//! `cargo run --release -p naves-export --example building-check sides <project dir>`
//! `cargo run --release -p naves-export --example building-check rows <project dir>`
//! `cargo run --release -p naves-export --example building-check town-heights <project dir> [picture dir]`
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
//! `groups` is the size of the groups of design 6.3 at 40, 45, 50, 51, 55 and 60 m real, without a build and without
//! the DayZ tools: how many groups of each kind and how many buildings they hold, the ten largest with the places of
//! OpenStreetMap in them and their extent, and of the groups at [`GROUP_M`] those that hold two places, with the
//! distance below which each would part and what that distance does to the rest of the map.
//!
//! `sides` is the side of a street a building belongs to (design 6.3, rule 4), the built-up ground of a village or a
//! town (design 6.4, rule 1) and who of it the choice keeps (6.4), without a build: how many main buildings and
//! landmarks of each kind of group have a side and how many are of a yard, how many sides there are and how many
//! buildings they hold, and of the ten largest groups the built-up ground, the ground of the real buildings in it and
//! the share covered, with the medians of that share for villages and for towns, which the design puts at 43 % and 56 %
//! at 1:2. Then the choice, with the provisional models of the installed DayZ Server (the only thing here that needs
//! it, no Wine): what the budget of `buildings.density` keeps of the main buildings, the landmarks and the
//! outbuildings of each kind of group, how much ground that covers and what share of the real ground stays, and the
//! same for the ten largest groups. The design expects about 15 % of the built-up ground covered and about a quarter of
//! a town's and a third of a village's real ground kept.
//!
//! `rows` is the houses of the streets of villages and towns on the ground, and the points of interest (design 6.7,
//! step 2, and 6.8; Task 19b). It builds the map as `place` does, so that the fronts are the roads the build made, and
//! takes the choice of `sides` (rule 5 of 6.6 first, then `choose` and `settle` per group) for the main buildings and
//! landmarks that stay. The groups of villages and towns are placed in the order of their lowest id: first the landmarks
//! of a group with `place_group`, then the houses of its street sides, main roads first and then by side, each front made
//! anew on the room as it then is. It prints how many houses stand by the row alone, at another place along the street
//! and with another model, how many are dropped for the room and for the ground, how far the houses the ground refused
//! moved, what became of the points of interest (own side or across a road, with a smaller model), the check of all of
//! them (overlaps, doors, hanging, buried: 0 expected), the earth and the time without the map build, and the ten
//! largest places. Nothing is written to the project.
//!
//! `town-heights` is the heights beside the streets of villages and towns (design 6.7 and 6.8, section 7). It builds
//! the map as `place` does and, for every main building of a village or a town whose wall is within 40 m real of a
//! small street, sets its model as the plan would give it at 2, 3, 4, 6, 8 and 10 map metres from the edge of the
//! street as built to the wall, on the side it really stands on, its walls along the street and its door to it as
//! `best_yaw` decides, and gives it a height with `Ground::seat` against the ground the roads hold, alone. It counts
//! by the grade of the street at the foot point and by the slope of the ground across it how many find a height, the
//! first setting that does, and what the refused ones would need; the ones whose outline lies on another road, rail,
//! water or lot are counted apart, as that is a matter of room and not of height. With a picture dir it also writes
//! three pictures from above (SVG, and PNG where a converter is there): Berchtesgaden, Schönau am Königssee and the
//! largest village of the map.
//!
//! `sites` reads and groups the buildings of the project's copy of OpenStreetMap (design 6.3; without the user's
//! edits, and without the DayZ tools) and prints how many there are, what is left out, the groups and roles, and every
//! landmark with the kind of its group and the tags of `building`, `amenity`, `shop` and `tourism` that decide what it
//! is, its own and those of what is inside it.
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
    Extent, NARROW_M, NarrowBlocks, RoadChanges, Served, apply, at_lots, driveways, exempt,
    farm_roads, grey_roads, narrow_blocks, service_roads, street_classes,
};
use naves_core::buildings::{
    Build, BuildingId, BuildingModel, BuildingPlan, BuildingReport, BuildingsBuilt, Built,
    Candidate, Category, DropReason, EarthReport, Fault, Foot as SideFoot, GROUP_M, Ground,
    GroundFault, Group, GroupItem, GroupKind, HouseWish, Item, LANDMARK_MOST, LEFT_M,
    MOVE_MAX_LANDMARK_M, MOVE_MAX_M, ModelSet, NoHeight, NoPlace, Obstacle, Part, PlaceInput,
    Placed, PlacedBuilding, PlanInput, REACH_M, ReadSites, Role, RowHouse, Seat, Shape, SideHouse,
    SideId, Site, Space, Standing, UserSites, apart_m, best_yaw, built_up_m2, category, centre_at,
    check, check_built, choose, feet, fits, footprint, front, fronts, groups, groups_at,
    held_ground, name_of, palace, place, place_group, place_side, plan, provisional, read_sites,
    roles, row as place_row, settle, shorter, smaller, stand_ins, touching, way_to_road, whole,
    worth, zero_at,
};
use naves_core::catalog::{Family, LineKind, RoadLook};
use naves_core::checks::PieceCheck;
use naves_core::dem::Dem;
use naves_core::edits::apply::apply_way_edits;
use naves_core::edits::ways::WayEdits;
use naves_core::features::{Feature, FeatureKind, road_features, small_streets};
use naves_core::fill::rng::hash_of;
use naves_core::flat::{Point, Rect, hull, push, segment_distance};
use naves_core::heightmap::{Heightmap, MapGeo, build_heightmap};
use naves_core::lot::LotArea;
use naves_core::lot::areas;
use naves_core::netclean::components;
use naves_core::objects::PlacedObject;
use naves_core::osm::{RawWay, assemble, land_from, ways_from};
use naves_core::osmcopy::project_data;
use naves_core::project::{Project, Scale};
use naves_core::rail::point_along;
use naves_core::roadnet::{
    RoadGraph, build_graph, chains, polyline_length, split_rails, stretch_ways,
};
use naves_core::stop::Stop;
use naves_core::surface::SurfaceClass;
use naves_core::surround::{BuiltLine, Followers, LineKind as MapKind, Surroundings};
use naves_core::validate::{Rule, Violation};
use naves_export::building_catalog::BuildingCatalog;
use naves_export::generate::{BuiltSpan, Generated, Stages, StreetPieces, generate_with};
use naves_export::tools::Tools;
use naves_formats::osm::OsmData;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: building-check streets <project dir> [dump dir] | colours <project dir> | follow <project dir> [dump dir] | sites <project dir> | models <project dir> | heights <project dir> | place <project dir> | walls <project dir> | groups <project dir> | sides <project dir> | rows <project dir> | town-heights <project dir> [picture dir]";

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
    println!(
        "the landmarks, with the tags of `building`, `amenity`, `shop` and `tourism` on them and inside them:"
    );
    print_landmarks(&read.sites, &found, &roles);
    Ok(())
}

/// A line per landmark of `sites`: the kind of its group and the tags that decide what it is, its own and those of
/// what is inside it (which count only where the building is no outbuilding).
fn print_landmarks(sites: &[Site], found: &[Group], roles: &[Role]) {
    let kinds: BTreeMap<usize, GroupKind> = found
        .iter()
        .flat_map(|group| group.members.iter().map(move |&i| (i, group.kind)))
        .collect();
    for (i, role) in roles.iter().enumerate() {
        if *role != Role::Landmark {
            continue;
        }
        let Some(site) = sites.get(i) else {
            continue;
        };
        let mut line = format!(
            "  {} {:?}",
            name_of(site.id),
            kinds.get(&i).copied().unwrap_or(GroupKind::Single)
        );
        write_tags(&mut line, &site.tags);
        for inside in &site.inside {
            let mut part = String::new();
            write_tags(&mut part, inside);
            if !part.is_empty() {
                line.push_str(" inside:");
                line.push_str(&part);
            }
        }
        println!("{line}");
    }
}

/// The four tags that decide what a building is, as `building=yes`.
fn write_tags(line: &mut String, tags: &BTreeMap<String, String>) {
    for key in ["building", "amenity", "shop", "tourism"] {
        if let Some(value) = tags.get(key) {
            line.push(' ');
            line.push_str(key);
            line.push('=');
            line.push_str(value);
        }
    }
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
    if command == "groups" {
        return group_sizes(Path::new(&dir));
    }
    if command == "sides" {
        return sides(Path::new(&dir));
    }
    if command == "rows" {
        return rows_of(Path::new(&dir));
    }
    if command == "town-heights" {
        return town_heights(Path::new(&dir), args.next().as_deref().map(Path::new));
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

// ---------------------------------------------------------------------------------------------
// The sizes of the groups and the places they hold (design 6.3 and section 7).
// ---------------------------------------------------------------------------------------------

/// The group distances measured, in real metres: the one of [`GROUP_M`] among the ones around it, from 40 to 60 in
/// steps of five.
const GROUP_DISTANCES: [f64; 6] = [40.0, 45.0, 50.0, 51.0, 55.0, 60.0];

/// A place counts for a group up to this far from one of its buildings, in real metres.
const PLACE_NEAR_M: f64 = 100.0;

/// The `place` values that name a settlement. A group that holds two of them may join two places.
const SETTLEMENTS: [&str; 7] = [
    "city",
    "town",
    "village",
    "hamlet",
    "suburb",
    "neighbourhood",
    "quarter",
];

/// A place of OpenStreetMap as the map draws it: a node with `place` and a name.
struct Place {
    /// The name as OpenStreetMap spells it.
    name: String,
    /// The value of `place`, e.g. `village`.
    kind: String,
    /// Where it is, in real metres.
    at: Point,
}

/// The `place` nodes of `data` that have a name and lie on the map, in real metres from its south-west corner.
fn places_of(data: &OsmData, frame: &MapGeo, project: &Project) -> Vec<Place> {
    let map_m = project.map_size_m();
    let horizontal = project.scale.horizontal;
    let mut out = Vec::new();
    for node in data.nodes.values() {
        let (Some(kind), Some(name)) = (node.tags.get("place"), node.tags.get("name")) else {
            continue;
        };
        let name = name.trim();
        let Ok((x, y)) = frame.to_map(node.lat, node.lon) else {
            continue;
        };
        let on_map = |v: f64| v.is_finite() && (0.0..=map_m).contains(&v);
        if name.is_empty() || !on_map(x) || !on_map(y) {
            continue;
        }
        out.push(Place {
            name: name.to_string(),
            kind: kind.clone(),
            at: (x / horizontal, y / horizontal),
        });
    }
    out
}

/// Whether `p` lies inside the ring `ring`, which does not repeat its first point.
fn inside(ring: &[Point], p: Point) -> bool {
    let mut within = false;
    let mut previous = ring.last().copied();
    for point in ring {
        let Some(before) = previous else { break };
        if (point.1 > p.1) != (before.1 > p.1)
            && p.0 < (before.0 - point.0) * (p.1 - point.1) / (before.1 - point.1) + point.0
        {
            within = !within;
        }
        previous = Some(*point);
    }
    within
}

/// How far `p` is from the rectangle `rect`, 0 inside it.
fn away_from(rect: &Rect, p: Point) -> f64 {
    let length = rect.along.0.hypot(rect.along.1);
    let (east, north) = if length > 0.0 && length.is_finite() {
        (rect.along.0 / length, rect.along.1 / length)
    } else {
        (1.0, 0.0)
    };
    let (dx, dy) = (p.0 - rect.centre.0, p.1 - rect.centre.1);
    let out_along = (dx * east + dy * north).abs() - rect.half.0.max(0.0);
    let out_across = (dy * east - dx * north).abs() - rect.half.1.max(0.0);
    out_along.max(0.0).hypot(out_across.max(0.0))
}

/// The real rectangle of `site`, in real metres from the south-west corner of the map.
fn real_rect(site: &Site, scale: &Scale) -> Rect {
    let horizontal = scale.horizontal;
    Rect {
        centre: (
            site.rect.centre.0 / horizontal,
            site.rect.centre.1 / horizontal,
        ),
        ..site.rect
    }
}

/// The places that lie in the hull of the buildings of `group` or within [`PLACE_NEAR_M`] of one of them: the
/// settlements first, by kind and name, then how many other places there are.
fn group_places<'a>(
    sites: &[Site],
    group: &Group,
    scale: &Scale,
    places: &'a [Place],
) -> (Vec<&'a Place>, usize) {
    let rects: Vec<Rect> = group
        .members
        .iter()
        .filter_map(|&i| sites.get(i))
        .map(|site| real_rect(site, scale))
        .collect();
    let corners: Vec<Point> = rects.iter().flat_map(Rect::corners).collect();
    let outline = hull(&corners);
    let (mut named, mut other) = (Vec::new(), 0_usize);
    for place in places {
        let near = inside(&outline, place.at)
            || rects
                .iter()
                .any(|rect| away_from(rect, place.at) <= PLACE_NEAR_M);
        if !near {
            continue;
        }
        if SETTLEMENTS.contains(&place.kind.as_str()) {
            named.push(place);
        } else {
            other += 1;
        }
    }
    named.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then(a.name.cmp(&b.name))
            .then(a.at.0.total_cmp(&b.at.0))
    });
    (named, other)
}

/// The width and height of the bounding box of the middle of `members` in reality, in metres.
fn extent_m(sites: &[Site], members: &[usize], scale: &Scale) -> (f64, f64) {
    let mut low = (f64::INFINITY, f64::INFINITY);
    let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for site in members.iter().filter_map(|&i| sites.get(i)) {
        let at = real_rect(site, scale).centre;
        low = (low.0.min(at.0), low.1.min(at.1));
        high = (high.0.max(at.0), high.1.max(at.1));
    }
    if low.0.is_finite() && high.0.is_finite() {
        (high.0 - low.0, high.1 - low.1)
    } else {
        (0.0, 0.0)
    }
}

/// How many places of different names `named` holds.
fn unique_names(named: &[&Place]) -> usize {
    let mut distinct: Vec<&str> = named.iter().map(|place| place.name.as_str()).collect();
    distinct.sort_unstable();
    distinct.dedup();
    distinct.len()
}

/// The names of the places of `group` for a line of a table.
fn place_words(named: &[&Place], other: usize) -> String {
    let mut words: Vec<String> = named
        .iter()
        .map(|place| format!("{} ({})", place.name, place.kind))
        .collect();
    if other > 0 {
        words.push(format!("{other} other places"));
    }
    if words.is_empty() {
        "no place".to_string()
    } else {
        words.join(", ")
    }
}

/// The sizes of the groups of the project's buildings at [`GROUP_DISTANCES`] (design 6.3, section 7): how many there
/// are of each kind and how many buildings they hold, the ten largest with the places in them, and the distance that
/// would part a group which holds two places.
fn group_sizes(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let read = read_sites(&data, &frame, &project.scale);
    let places = places_of(&data, &frame, &project);
    let sites = &read.sites;
    println!(
        "buildings: {}, place nodes: {}; the constant of `groups` is {GROUP_M} m",
        sites.len(),
        places.len()
    );
    let kinds = [
        GroupKind::Single,
        GroupKind::Farm,
        GroupKind::Village,
        GroupKind::Town,
    ];
    for &distance in &GROUP_DISTANCES {
        let started = Instant::now();
        let found = groups_at(sites, &project.scale, distance);
        let mut counts: Vec<(usize, usize)> = vec![(0, 0); kinds.len()];
        for group in &found {
            let slot = kinds
                .iter()
                .position(|k| *k == group.kind)
                .unwrap_or_default();
            if let Some(entry) = counts.get_mut(slot) {
                entry.0 += 1;
                entry.1 += group.members.len();
            }
        }
        let mut with_two = 0;
        let mut largest: Vec<&Group> = found.iter().collect();
        largest.sort_by(|a, b| {
            b.members
                .len()
                .cmp(&a.members.len())
                .then(a.members.first().cmp(&b.members.first()))
        });
        let mut lines: Vec<String> = Vec::new();
        for group in largest.iter().take(10) {
            let (yes, other) = group_places(sites, group, &project.scale, &places);
            with_two += usize::from(yes.len() > 1);
            let (wide, tall) = extent_m(sites, &group.members, &project.scale);
            lines.push(format!(
                "  {:5} buildings  {:?}  {:5.0} x {:5.0} m  {}",
                group.members.len(),
                group.kind,
                wide,
                tall,
                place_words(&yes, other)
            ));
        }
        let rows: Vec<String> = kinds
            .iter()
            .zip(&counts)
            .map(|(kind, (groups, buildings))| format!("{kind:?} {groups}/{buildings}"))
            .collect();
        println!(
            "\n== at {distance:.0} m: {} groups in {:.3} s; (groups, buildings) {}",
            found.len(),
            started.elapsed().as_secs_f64(),
            rows.join(", ")
        );
        println!("   the ten largest (buildings, kind, extent in real metres, places):");
        for line in lines {
            println!("{line}");
        }
        println!("   of the ten largest, with more than one place: {with_two}");
    }
    print_parting(sites, &places, &project);
    Ok(())
}

/// The side of a street a building belongs to and the built-up ground of a village or a town (design 6.3, rule 4 and
/// 6.4, rule 1), without a build and without the DayZ tools: the roads at their places, the groups, the roles and the
/// feet, then the sizes of the sides and the share of the ground the real buildings of a group cover. The water is left
/// out of the ground here: the project's lakes are read by the build, which this does not run.
fn sides(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let scale = &project.scale;
    let started = Instant::now();
    let read = read_sites(&data, &frame, scale);
    let sites = &read.sites;
    let found = groups(sites, scale);
    let assigned = roles(sites, &found, scale);
    let window = frame.window(100.0)?;
    let ways = ways_from(&data, window);
    let mut features = road_features(&ways, &frame, project.map_size_m());
    small_streets(&mut features);
    let graph = build_graph(&features);
    let roads = split_rails(&graph).0;
    let beside = feet(sites, &found, &assigned, &roads, scale);
    println!(
        "sites: {}, groups: {}; the roads, the groups, the roles and the sides in {:.3} s",
        sites.len(),
        found.len(),
        started.elapsed().as_secs_f64()
    );
    print_side_counts(&found, &assigned, &beside);
    print_side_sizes(&beside);
    print_ground(sites, &found, scale);
    let side_len = side_lengths(&roads);
    let tools = Tools::locate()?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let set = ModelSet::new(catalog.models());
    let touches = touching(sites, &found, &assigned, scale);
    // rule 5 of 6.6 comes before the choice (6.3 rule 4 (a)): how many streets leave no room for houses between them
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let (lots, _) = areas(&land_from(&data, window), &frame);
    let classes = street_classes(&ways);
    let landmarks: Vec<SideId> = beside
        .iter()
        .zip(&assigned)
        .filter(|(_, role)| **role == Role::Landmark)
        .filter_map(|(foot, _)| foot.as_ref().map(|foot| foot.side.clone()))
        .collect();
    let served = Served {
        sites,
        groups: &found,
        chosen: &[],
        classes: &classes,
        scale,
    };
    let untouched = exempt(&lots, cell_m);
    let mut changes = RoadChanges::default();
    let started = Instant::now();
    let count = narrow_blocks(
        &roads,
        &features,
        &served,
        &lots,
        &landmarks,
        &untouched,
        &mut changes,
    );
    let gone = started.elapsed().as_secs_f64();
    let after = apply(&roads, &changes);
    print_narrow(&count, &roads, &after, &changes, &data, gone);
    let input = ChoiceInput {
        sites,
        found: &found,
        roles: &assigned,
        beside: &beside,
        side_len: &side_len,
        set: &set,
        touches: &touches,
        density: project.buildings.density,
        seed: project.buildings.seed,
    };
    print_landmark_models(&input);
    print_choice(&input, "with the roads as they are");
    if changes.stretches.is_empty() {
        return Ok(());
    }
    // the same choice on the roads as rule 5 leaves them
    let beside = feet(sites, &found, &assigned, &after, scale);
    let side_len = side_lengths(&after);
    let input = ChoiceInput {
        sites,
        found: &found,
        roles: &assigned,
        beside: &beside,
        side_len: &side_len,
        set: &set,
        touches: &touches,
        density: project.buildings.density,
        seed: project.buildings.seed,
    };
    print_choice(&input, "with rule 5 on");
    Ok(())
}

/// What rule 5 of design 6.6 found and what it took away: the blocks, the streets that go by class and length, why the
/// blocks that stay narrow keep their streets, and the longest streets that go with their names and a place to look.
fn print_narrow(
    count: &NarrowBlocks,
    before: &RoadGraph,
    after: &RoadGraph,
    changes: &RoadChanges,
    data: &OsmData,
    seconds: f64,
) {
    println!(
        "\nthe blocks too narrow for houses (rule 5 of 6.6, less than {NARROW_M:.0} m of free ground), in {seconds:.3} s:"
    );
    println!(
        "  blocks that hold a village or town building: {}, of them too narrow at first: {}; stretch ids {} -> {}, streets {} -> {}",
        count.blocks,
        count.narrow,
        before.stretches.len(),
        after.stretches.len(),
        before.stretches.iter().filter(|s| s.drivable).count(),
        after.stretches.iter().filter(|s| s.drivable).count()
    );
    for (class, &(many, metres)) in &count.taken {
        println!("  {class:?}: {many} streets go, {metres:.0} m");
    }
    let kept: Vec<String> = count
        .kept
        .iter()
        .map(|(reason, many)| format!("{reason} {many}"))
        .collect();
    println!(
        "  the streets a block that stays narrow must keep: {}",
        kept.join(", ")
    );
    let mut gone: Vec<(f64, String, String)> = changes
        .stretches
        .iter()
        .filter(|(_, c)| c.extent.is_some())
        .filter_map(|(id, _)| {
            let stretch = before.stretches.iter().find(|s| &s.id == id)?;
            let way = stretch_ways(id).first().copied()?;
            let name = data
                .ways
                .get(&way)
                .and_then(|w| w.tags.get("name").cloned())
                .unwrap_or_else(|| format!("way {way}"));
            let (x, y) = match (stretch.points.first(), stretch.points.last()) {
                (Some(a), Some(b)) => (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1)),
                _ => (f64::NAN, f64::NAN),
            };
            Some((
                polyline_length(&stretch.points),
                name,
                format!("({x:.0}, {y:.0})"),
            ))
        })
        .collect();
    gone.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    println!("  the streets that go, the longest first:");
    for (length, name, at) in gone.iter().take(10) {
        println!("    {length:6.0} m  {name}  at {at}");
    }
    let everything: f64 = gone.iter().map(|(length, ..)| length).sum();
    println!("  {} streets go, {everything:.0} m in all", gone.len());
}

/// How many main buildings and landmarks of each kind of group have a side of a street, and how many are of a yard.
fn print_side_counts(found: &[Group], assigned: &[Role], beside: &[Option<SideFoot>]) {
    for kind in [
        GroupKind::Single,
        GroupKind::Farm,
        GroupKind::Village,
        GroupKind::Town,
    ] {
        let (mut main_side, mut main_yard, mut mark_side, mut mark_yard) = (0, 0, 0, 0);
        for members in found
            .iter()
            .filter(|group| group.kind == kind)
            .map(|group| &group.members)
        {
            for i in members.iter().copied() {
                let Some(role) = assigned.get(i) else {
                    continue;
                };
                let has = beside.get(i).is_some_and(Option::is_some);
                match (role, has) {
                    (Role::Main, true) => main_side += 1,
                    (Role::Main, false) => main_yard += 1,
                    (Role::Landmark, true) => mark_side += 1,
                    (Role::Landmark, false) => mark_yard += 1,
                    (Role::Outbuilding, _) => {}
                }
            }
        }
        println!(
            "{kind:?}: main buildings {main_side} with a side, {main_yard} in a yard; landmarks {mark_side} with a side, {mark_yard} in a yard"
        );
    }
}

/// How many sides of streets there are, and how many main buildings and landmarks stand on one.
fn print_side_sizes(beside: &[Option<SideFoot>]) {
    let mut per_side: BTreeMap<(&str, bool), usize> = BTreeMap::new();
    for foot in beside.iter().flatten() {
        *per_side
            .entry((foot.side.stretch.as_str(), foot.side.left))
            .or_default() += 1;
    }
    let mut houses: Vec<f64> = per_side.values().map(|&n| n as f64).collect();
    houses.sort_by(f64::total_cmp);
    println!(
        "sides: {}; main buildings and landmarks on one: median {}, 90 % {}, most {}",
        houses.len(),
        nearest_rank(&houses, 50),
        nearest_rank(&houses, 90),
        houses.last().copied().unwrap_or_default()
    );
}

/// The built-up ground of every village and town, the ground of their real buildings and the share of it they cover:
/// the ten largest with their figures, then the medians of the share, which the design puts at 43 % for a village and
/// 56 % for a town at 1:2.
fn print_ground(sites: &[Site], found: &[Group], scale: &Scale) {
    let mut largest: Vec<&Group> = found
        .iter()
        .filter(|group| matches!(group.kind, GroupKind::Village | GroupKind::Town))
        .collect();
    largest.sort_by(|a, b| {
        b.members
            .len()
            .cmp(&a.members.len())
            .then(a.members.first().cmp(&b.members.first()))
    });
    let started = Instant::now();
    let (mut villages, mut towns): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut lines: Vec<String> = Vec::new();
    for (n, group) in largest.iter().enumerate() {
        let ground = built_up_m2(sites, &group.members, &|_| false);
        let built: f64 = group
            .members
            .iter()
            .filter_map(|&i| sites.get(i))
            .map(|site| site.area_m2)
            .sum();
        let share = if ground > 0.0 { built / ground } else { 0.0 };
        match group.kind {
            GroupKind::Town => towns.push(share),
            _ => villages.push(share),
        }
        if n < 10 {
            let (wide, tall) = extent_m(sites, &group.members, scale);
            lines.push(format!(
                "  {:5} buildings {:?} {:5.0} x {:5.0} m: ground {:8.0} m², real buildings {:7.0} m², covered {:5.1} %",
                group.members.len(),
                group.kind,
                wide,
                tall,
                ground,
                built,
                100.0 * share
            ));
        }
    }
    println!(
        "the built-up ground of the villages and towns in {:.3} s (without water):",
        started.elapsed().as_secs_f64()
    );
    for line in lines {
        println!("{line}");
    }
    for (kind, want, mut shares) in [
        (GroupKind::Village, 43.0, villages),
        (GroupKind::Town, 56.0, towns),
    ] {
        shares.sort_by(f64::total_cmp);
        println!(
            "{kind:?}: {} of them, covered median {:.1} %, 90 % {:.1} %, most {:.1} %; the design says about {want:.0} % at 1:2",
            shares.len(),
            100.0 * median(&shares),
            100.0 * nearest_rank(&shares, 90),
            100.0 * shares.last().copied().unwrap_or_default()
        );
    }
}

/// The middle of the values of `sorted`.
fn median(sorted: &[f64]) -> f64 {
    let Some(middle) = sorted.len().checked_div(2) else {
        return 0.0;
    };
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len().is_multiple_of(2) {
        match (sorted.get(middle.wrapping_sub(1)), sorted.get(middle)) {
            (Some(low), Some(high)) => f64::midpoint(*low, *high),
            _ => 0.0,
        }
    } else {
        sorted.get(middle).copied().unwrap_or_default()
    }
}

/// The value at the `share`th percentile of `sorted`, by the nearest rank; 0 for none.
fn nearest_rank(sorted: &[f64], share: usize) -> f64 {
    let at = (sorted.len() * share).div_ceil(100).max(1);
    sorted.get(at - 1).copied().unwrap_or_default()
}

/// The gap the choice of design 6.4 keeps between two main buildings of a side, in real metres.
const MIN_GAP_M: f64 = 4.0;

/// The length of every side of every stretch of the roads, in map metres: what the fronts and the gaps of the
/// buildings of a side have to fit in.
fn side_lengths(roads: &RoadGraph) -> BTreeMap<SideId, f64> {
    let mut lengths = BTreeMap::new();
    for stretch in &roads.stretches {
        let len = polyline_length(&stretch.points);
        for left in [true, false] {
            lengths.insert(
                SideId {
                    stretch: stretch.id.clone(),
                    left,
                },
                len,
            );
        }
    }
    lengths
}

/// What the choice of design 6.4 needs of a project.
struct ChoiceInput<'a> {
    sites: &'a [Site],
    found: &'a [Group],
    roles: &'a [Role],
    beside: &'a [Option<SideFoot>],
    side_len: &'a BTreeMap<SideId, f64>,
    set: &'a ModelSet<'a>,
    touches: &'a [bool],
    density: f64,
    seed: u64,
}

/// What one stage of design 6.4 keeps of a group.
#[derive(Default)]
struct Stage {
    /// Buildings that stay of all there are, by role.
    main: (usize, usize),
    landmarks: (usize, usize),
    sheds: (usize, usize),
    /// What those that stay cover, in square metres of the map: landmarks, main buildings, outbuildings.
    ground: (f64, f64, f64),
    /// The real ground of the main buildings that stay, in square metres.
    real_main: f64,
    /// How many sides had a main building or a landmark and have none left.
    emptied: usize,
}

impl Stage {
    fn covered(&self, ground: f64) -> f64 {
        share(self.ground.0 + self.ground.1 + self.ground.2, ground)
    }
}

/// What one stage kept of the candidates of a group.
fn keep_stage(sites: &[Site], cands: &[Candidate], keeps: &[bool]) -> Stage {
    let mut stage = Stage::default();
    for (at, cand) in cands.iter().enumerate() {
        let stays = keeps.get(at).copied().unwrap_or(false);
        let count = match cand.role {
            Role::Main => &mut stage.main,
            Role::Landmark => &mut stage.landmarks,
            Role::Outbuilding => &mut stage.sheds,
        };
        count.1 += 1;
        if !stays {
            continue;
        }
        count.0 += 1;
        let half = cand.outline.half;
        let area = 4.0 * half.0 * half.1;
        match cand.role {
            Role::Main => {
                stage.ground.1 += area;
                stage.real_main += sites.get(cand.site).map_or(0.0, |site| site.area_m2);
            }
            Role::Landmark => stage.ground.0 += area,
            Role::Outbuilding => stage.ground.2 += area,
        }
    }
    // the sides that had somebody and have nobody any more
    let mut per_side: BTreeMap<Option<(String, bool)>, (usize, usize)> = BTreeMap::new();
    for (at, cand) in cands.iter().enumerate() {
        if cand.role == Role::Outbuilding {
            continue;
        }
        let key = cand
            .foot
            .as_ref()
            .map(|foot| (foot.side.stretch.clone(), foot.side.left));
        let entry = per_side.entry(key).or_default();
        entry.0 += 1;
        entry.1 += usize::from(keeps.get(at).copied().unwrap_or(false));
    }
    stage.emptied = per_side
        .values()
        .filter(|&&(all, kept)| all > 0 && kept == 0)
        .count();
    stage
}

/// Why a group that is over its budget is over it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Over {
    /// The landmarks alone cover more than the budget.
    Landmarks,
    /// Nobody stands within 10 m of the main buildings that may go any more.
    Loose,
    /// Neither: something else holds the rest, a side too short or a place taken.
    Other,
}

/// Whether a side has main buildings that may go and none of them stands within 10 m of another building that stays
/// (rule 2), which is what stops the thinning of that side.
fn loose_side(cands: &[Candidate], keeps: &[bool]) -> bool {
    let stays = |i: usize| keeps.get(i).copied().unwrap_or(false);
    let mut sides: BTreeMap<Option<(String, bool)>, (usize, bool)> = BTreeMap::new();
    for (i, one) in cands.iter().enumerate() {
        if !stays(i) || one.role != Role::Main || one.wanted {
            continue;
        }
        let crowded = cands.iter().enumerate().any(|(j, other)| {
            j != i
                && stays(j)
                && other.role != Role::Outbuilding
                && apart(&one.outline, &other.outline) <= 10.0
        });
        let key = one
            .foot
            .as_ref()
            .map(|foot| (foot.side.stretch.clone(), foot.side.left));
        let entry = sides.entry(key).or_default();
        entry.0 += 1;
        entry.1 |= crowded;
    }
    sides.values().any(|&(mains, any)| mains > 0 && !any)
}

/// The gap between two outlines at their scaled places, in metres; 0 when they touch or one holds the other.
fn apart(a: &Rect, b: &Rect) -> f64 {
    if push(a, b, 0.0).is_some() {
        return 0.0;
    }
    let mut least = f64::INFINITY;
    for corner in a.corners() {
        least = least.min(b.distance(corner));
    }
    for corner in b.corners() {
        least = least.min(a.distance(corner));
    }
    least
}

/// What the choice and the handing out made of one village or town.
struct Kept {
    kind: GroupKind,
    /// How many buildings of the group are members at all.
    members: usize,
    /// The built-up ground the budget is measured on, and the budget itself, in square metres of the map.
    ground: f64,
    budget: f64,
    /// What the choice and then the handing out keep.
    chosen: Stage,
    settled: Stage,
    /// The real ground of all main buildings of the group, in square metres, for the average.
    real_main: f64,
    /// The real ground of all its buildings before any choice.
    real_before: f64,
    /// How many sides of the group the fronts and gaps of all its buildings are too long for, and by how much in all.
    over: Vec<f64>,
    /// How many main buildings and landmarks got no model and are measured with their real rectangle.
    without_model: usize,
    /// Why it is over its budget, if it is.
    why: Option<Over>,
}

/// The choice of design 6.4 for one group, as the plan makes it: `choose`, then `settle` with the same sides.
fn kept_of(input: &ChoiceInput<'_>, group: &Group) -> Kept {
    let mut cands: Vec<Candidate> = Vec::new();
    let mut without_model = 0;
    let (mut real_before, mut real_main, mut members) = (0.0, 0.0, 0_usize);
    for &i in &group.members {
        let (Some(site), Some(role)) = (input.sites.get(i), input.roles.get(i)) else {
            continue;
        };
        members += 1;
        real_before += site.area_m2;
        let standing = Standing {
            group: group.kind,
            role: *role,
        };
        let touches = input.touches.get(i).copied().unwrap_or(false);
        let wanted = category(site, group.kind, *role, false, touches);
        let shape = provisional(site, wanted, standing, input.set, input.seed)
            .map(|model| model.shape.rect);
        if shape.is_none() {
            without_model += 1;
        }
        if *role == Role::Main {
            real_main += site.area_m2;
        }
        // the model at the place of the real building, turned the way the building is
        let rect = shape.unwrap_or(site.rect);
        cands.push(Candidate {
            site: i,
            role: *role,
            wanted: false,
            outline: Rect {
                centre: site.rect.centre,
                along: site.rect.along,
                half: rect.half,
            },
            // the side along the street: the long one, as the rows of design 6.7 will stand
            front_m: 2.0 * rect.half.0.max(rect.half.1),
            foot: if *role == Role::Outbuilding {
                None
            } else {
                input.beside.get(i).and_then(Option::clone)
            },
        });
    }
    let ground = built_up_m2(input.sites, &group.members, &|_| false);
    let budget = input.density * ground;
    let chosen = choose(&cands, input.sites, budget, input.side_len, MIN_GAP_M);
    let mut settled = chosen.clone();
    settle(
        &mut settled,
        &cands,
        input.sites,
        budget,
        input.side_len,
        MIN_GAP_M,
    );
    // the sides of the group, and how much too long their fronts and gaps are before the choice
    let mut sides: BTreeMap<SideId, Vec<f64>> = BTreeMap::new();
    for cand in &cands {
        let Some(foot) = cand.foot.as_ref() else {
            continue;
        };
        sides
            .entry(foot.side.clone())
            .or_default()
            .push(cand.front_m);
    }
    let mut over = Vec::new();
    for (side, fronts) in sides {
        let Some(&len) = input.side_len.get(&side) else {
            continue;
        };
        let total: f64 = fronts.iter().sum::<f64>()
            + MIN_GAP_M
                * f64::from(u32::try_from(fronts.len().saturating_sub(1)).unwrap_or(u32::MAX));
        if total > len {
            over.push(total - len);
        }
    }
    let after = keep_stage(input.sites, &cands, &settled);
    let why = if after.ground.0 + after.ground.1 + after.ground.2 > budget {
        if after.ground.0 >= budget {
            Some(Over::Landmarks)
        } else if loose_side(&cands, &settled) {
            Some(Over::Loose)
        } else {
            Some(Over::Other)
        }
    } else {
        None
    };
    Kept {
        kind: group.kind,
        members,
        ground,
        budget,
        chosen: keep_stage(input.sites, &cands, &chosen),
        settled: after,
        real_main,
        real_before,
        over,
        without_model,
        why,
    }
}

/// What one stage of the choice kept of these groups, in all and in the medians.
fn print_stage(title: &str, of: &[&Kept], stage_of: fn(&Kept) -> &Stage) {
    let real_main: f64 = of.iter().map(|one| one.real_main).sum();
    let (mut main, mut mark, mut shed) = ((0, 0), (0, 0), (0, 0));
    let (mut by_mark, mut by_main, mut by_shed) = (0.0, 0.0, 0.0);
    let (mut emptied, mut real) = (0, 0.0);
    let mut covered: Vec<f64> = Vec::new();
    let mut kept_share: Vec<f64> = Vec::new();
    for one in of {
        let some = stage_of(one);
        for (into, part) in [
            (&mut main, some.main),
            (&mut mark, some.landmarks),
            (&mut shed, some.sheds),
        ] {
            into.0 += part.0;
            into.1 += part.1;
        }
        by_mark += some.ground.0;
        by_main += some.ground.1;
        by_shed += some.ground.2;
        emptied += some.emptied;
        real += some.real_main;
        covered.push(some.covered(one.ground));
        kept_share.push(share(some.real_main, one.real_main));
    }
    covered.sort_by(f64::total_cmp);
    kept_share.sort_by(f64::total_cmp);
    let areas = by_mark + by_main + by_shed;
    println!(
        "  {title}: main buildings {} of {}, landmarks {} of {}, outbuildings {} of {}; real main ground {real:.0} of {real_main:.0} m² ({:.0} %, median {:.0} %)",
        main.0,
        main.1,
        mark.0,
        mark.1,
        shed.0,
        shed.1,
        share(real, real_main),
        median(&kept_share)
    );
    println!(
        "     covered: median {:.1} % of the built-up ground, 10 % {:.1} %, 90 % {:.1} %; of that ground are landmarks {:.0} %, main buildings {:.0} %, outbuildings {:.0} %",
        median(&covered),
        nearest_rank(&covered, 10),
        nearest_rank(&covered, 90),
        share(by_mark, areas),
        share(by_main, areas),
        share(by_shed, areas)
    );
    println!(
        "     a main building that stays covers {:.0} m² of the map against {:.0} m² of real ground of all of them; sides that had somebody and have nobody left: {emptied}",
        by_main / f64::from(u32::try_from(main.0).unwrap_or(u32::MAX)).max(1.0),
        real_main / f64::from(u32::try_from(main.1).unwrap_or(u32::MAX)).max(1.0)
    );
}

/// A share as a percentage, 0 for no ground at all.
fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        100.0 * part / whole
    } else {
        0.0
    }
}

/// What the choice and the handing out keep of the villages and towns, by kind of group and for the ten largest.
fn print_choice(input: &ChoiceInput<'_>, title: &str) {
    let started = Instant::now();
    let mut kept: Vec<Kept> = Vec::new();
    for group in input.found {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        kept.push(kept_of(input, group));
    }
    println!(
        "\n{title}: the choice of design 6.4 at a density of {:.3}, with the provisional models, and then the handing out, in {:.3} s:",
        input.density,
        started.elapsed().as_secs_f64()
    );
    for kind in [GroupKind::Village, GroupKind::Town] {
        let of: Vec<&Kept> = kept.iter().filter(|one| one.kind == kind).collect();
        if of.is_empty() {
            continue;
        }
        let groups = of.len();
        let members: usize = of.iter().map(|one| one.members).sum();
        let without: usize = of.iter().map(|one| one.without_model).sum();
        let over_sides: usize = of.iter().map(|one| one.over.len()).sum();
        let over_m: f64 = of.iter().flat_map(|one| one.over.iter().copied()).sum();
        let real_before: f64 = of.iter().map(|one| one.real_before).sum();
        let budget: f64 = of.iter().map(|one| one.budget).sum();
        let mut why = [0_usize; 3];
        for one in &of {
            match one.why {
                Some(Over::Landmarks) => why[0] += 1,
                Some(Over::Loose) => why[1] += 1,
                Some(Over::Other) => why[2] += 1,
                None => {}
            }
        }
        println!(
            "{kind:?}: {groups} groups, {members} buildings, real ground {real_before:.0} m², budget {budget:.0} m²"
        );
        print_stage("after the choice", &of, |one| &one.chosen);
        print_stage("after the handing out", &of, |one| &one.settled);
        println!(
            "  sides too long for their stretch before the choice: {over_sides}, {over_m:.0} m too long in all, {:.1} m each; {without} buildings without a model; over the budget: {} of {groups} groups, {} with the landmarks alone, {} with nobody crowded, {} neither",
            over_m / f64::from(u32::try_from(over_sides).unwrap_or(u32::MAX)).max(1.0),
            why[0] + why[1] + why[2],
            why[0],
            why[1],
            why[2]
        );
    }
    let mut largest: Vec<&Kept> = kept.iter().collect();
    largest.sort_by_key(|one| usize::MAX - one.members);
    println!("  the ten largest (after the choice -> after the handing out):");
    for one in largest.iter().take(10) {
        println!(
            "  {:5} buildings {:?}: main {} -> {} of {}, landmarks {} of {}, outbuildings {} -> {} of {}; ground {:8.0} m², budget {:7.0} m², covered {:4.1} % -> {:4.1} %, real main kept {:4.1} % -> {:4.1} %{}",
            one.members,
            one.kind,
            one.chosen.main.0,
            one.settled.main.0,
            one.chosen.main.1,
            one.chosen.landmarks.0,
            one.chosen.landmarks.1,
            one.chosen.sheds.0,
            one.settled.sheds.0,
            one.chosen.sheds.1,
            one.ground,
            one.budget,
            one.chosen.covered(one.ground),
            one.settled.covered(one.ground),
            share(one.chosen.real_main, one.real_main),
            share(one.settled.real_main, one.real_main),
            match one.why {
                Some(Over::Landmarks) => ", over the budget: landmarks alone",
                Some(Over::Loose) => ", over the budget: nobody crowded",
                Some(Over::Other) => ", over the budget: neither",
                None => "",
            }
        );
    }
}

/// The landmarks of the villages and towns, by category: how many there are, their real ground and the ground their
/// models cover. Then every landmark whose model covers over [`LANDMARK_MOST`] times its real ground, the largest first:
/// each of those takes the room of the houses of its group.
fn print_landmark_models(input: &ChoiceInput<'_>) {
    let mut per: BTreeMap<Category, (usize, f64, f64)> = BTreeMap::new();
    let mut over: Vec<(usize, &Site, Category, f64, f64)> = Vec::new();
    for group in input.found {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        for &i in &group.members {
            let (Some(site), Some(&role)) = (input.sites.get(i), input.roles.get(i)) else {
                continue;
            };
            if role != Role::Landmark || site.area_m2 <= 0.0 {
                continue;
            }
            let touches = input.touches.get(i).copied().unwrap_or(false);
            let of = category(site, group.kind, role, false, touches);
            let standing = Standing {
                group: group.kind,
                role,
            };
            // a landmark without a model is measured with its real rectangle, as the choice does
            let ground = provisional(site, of, standing, input.set, input.seed)
                .map_or(site.area_m2, |model| {
                    4.0 * model.shape.rect.half.0 * model.shape.rect.half.1
                });
            let entry = per.entry(of).or_default();
            entry.0 += 1;
            entry.1 += site.area_m2;
            entry.2 += ground;
            if ground > LANDMARK_MOST * site.area_m2 {
                over.push((group.members.len(), site, of, site.area_m2, ground));
            }
        }
    }
    let all = per.values().fold((0, 0.0, 0.0), |(n, real, ground), part| {
        (n + part.0, real + part.1, ground + part.2)
    });
    println!(
        "\nthe landmarks of the villages and towns, by category (the real ground, and the ground of their models):"
    );
    for (of, &(count, real, ground)) in &per {
        println!(
            "  {:>12}: {count:4} landmarks, real {real:7.0} m², models {ground:7.0} m² ({:5.0} %)",
            format!("{of:?}"),
            share(ground, real)
        );
    }
    println!(
        "  {:>12}: {:4} landmarks, real {:7.0} m², models {:7.0} m² ({:5.0} %)",
        "in all",
        all.0,
        all.1,
        all.2,
        share(all.2, all.1)
    );
    over.sort_by(|a, b| {
        (b.4 / b.3)
            .total_cmp(&(a.4 / a.3))
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    println!(
        "  over {LANDMARK_MOST:.1} times their real ground: {}",
        over.len()
    );
    for (members, site, of, real, ground) in over {
        println!(
            "     {:>12?} {:6.0} m² real, model {ground:6.0} m² ({:.1} times), a group of {members}, {:?}",
            of,
            real,
            ground / real,
            site.id
        );
    }
}

/// What the build measured on the road piece nearest to `at`: its grade over 12.5 m, its fall across, and the side
/// slope of the ground as it was. NaN where there is no piece.
fn piece_at(pieces: &[PieceCheck], at: Point) -> (f64, f64, f64) {
    let near = pieces
        .iter()
        .map(|piece| {
            let (_, away) = nearest_on_segment(at, piece.start, piece.end);
            (away, piece)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    near.map_or((f64::NAN, f64::NAN, f64::NAN), |(_, piece)| {
        (piece.grade, piece.cross_fall, piece.side_slope)
    })
}

/// The building of `group` nearest to `place`, in real metres.
fn nearest_building(sites: &[Site], group: &Group, place: &Place, scale: &Scale) -> Option<usize> {
    group
        .members
        .iter()
        .copied()
        .filter_map(|i| {
            let site = sites.get(i)?;
            Some((i, away_from(&real_rect(site, scale), place.at)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(i, _)| i)
}

/// The groups at [`GROUP_M`] that hold more than one settlement place, and how far the constant has to fall before
/// each pair of places parts: which places they are, the distance, and what just below the largest of them does to the
/// rest of the map.
#[expect(
    clippy::too_many_lines,
    reason = "a developer tool: the pairs of places, the distance, and what it does to the map"
)]
fn print_parting(sites: &[Site], places: &[Place], project: &Project) {
    let found = groups_at(sites, &project.scale, GROUP_M);
    let mut pairs: Vec<(f64, &Group, &Place, &Place)> = Vec::new();
    for group in &found {
        let (named, _) = group_places(sites, group, &project.scale, places);
        if unique_names(&named) < 2 {
            continue;
        }
        for (at, one) in named.iter().enumerate() {
            for other in named.iter().skip(at + 1) {
                if one.name == other.name {
                    continue;
                }
                let (Some(a), Some(b)) = (
                    nearest_building(sites, group, one, &project.scale),
                    nearest_building(sites, group, other, &project.scale),
                ) else {
                    continue;
                };
                let apart = apart_m(sites, &group.members, a, b, &project.scale);
                pairs.push((apart, group, one, other));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let joined = unique_names_of(&pairs);
    println!(
        "\n== at {GROUP_M} m, {} groups hold more than one place: {} of them, {} pairs of two places",
        found.len(),
        joined,
        pairs.len()
    );
    println!("   the pairs that part first (distance, buildings of the group, the two places):");
    for (apart, group, one, other) in pairs.iter().take(WORST) {
        println!(
            "  {apart:6.2} m  {:5} buildings  {} ({}) and {} ({})",
            group.members.len(),
            one.name,
            one.kind,
            other.name,
            other.kind
        );
    }
    let Some((apart, group, one, other)) = pairs.first() else {
        return;
    };
    println!(
        "   the largest distance that parts two places is {apart:.2} m: {} and {} stand together up to it, in a \
         group of {} buildings",
        one.name,
        other.name,
        group.members.len()
    );
    let below = *apart - 0.1;
    let lower = groups_at(sites, &project.scale, below);
    let parts: Vec<&Group> = lower
        .iter()
        .filter(|small| group.members.iter().any(|i| small.members.contains(i)))
        .collect();
    println!(
        "   just below it, at {below:.2} m, that group is {} parts:",
        parts.len()
    );
    for part in &parts {
        let (yes, other) = group_places(sites, part, &project.scale, places);
        println!(
            "     {:5} buildings: {}",
            part.members.len(),
            place_words(&yes, other)
        );
    }
    let parting: Vec<(f64, &Group, &Place, &Place)> = pairs
        .iter()
        .filter(|(was, _, _, _)| *was < below)
        .map(|&(was, group, one, other)| (was, group, one, other))
        .collect();
    println!(
        "   at {below:.2} m the map has {} groups (was {}); {} of the {} pairs part, in {} groups:",
        lower.len(),
        found.len(),
        parting.len(),
        pairs.len(),
        unique_names_of(&parting)
    );
    let kinds = [
        GroupKind::Single,
        GroupKind::Farm,
        GroupKind::Village,
        GroupKind::Town,
    ];
    let by_kind = |list: &[Group]| -> String {
        kinds
            .iter()
            .map(|kind| {
                let n = list.iter().filter(|g| g.kind == *kind).count();
                format!("{kind:?} {n}")
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("   by kind at {GROUP_M} m: {}", by_kind(&found));
    println!("   by kind at {below:.2} m: {}", by_kind(&lower));
}

/// How many groups the pairs in `pairs` are in.
fn unique_names_of<T>(pairs: &[(f64, &Group, T, T)]) -> usize {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (_, group, _, _) in pairs {
        if !groups.iter().any(|seen| seen == &group.members) {
            groups.push(group.members.clone());
        }
    }
    groups.len()
}

// ---------------------------------------------------------------------------------------------
// The heights beside the streets of villages and towns (design 6.7, 6.8 and section 7).
// ---------------------------------------------------------------------------------------------

/// How far from the edge of a street to the wall a house beside it is tried, in map metres.
const SETBACKS_M: [f64; 6] = [2.0, 3.0, 4.0, 6.0, 8.0, 10.0];

/// A main building of a village or a town is beside a street up to this far from its wall, in real metres.
const BESIDE_M: f64 = 40.0;

/// The stretch of a street over which its grade counts, in map metres.
const GRADE_M: f64 = 20.0;

/// The width over which the slope of the ground across a street is measured, in map metres.
const CROSS_M: f64 = 10.0;

/// How far along its street a refused building is tried, in map metres.
const ALONG_TRY_M: f64 = 10.0;

/// The earth a refused building is allowed where the question is how much it would need, in metres.
const LIFTED_M: f64 = 100.0;

/// The bounds of the classes of the grade of a street, in percent: 0-5, 5-8, 8-10, 10-15, over 15.
const GRADE_BOUNDS: [f64; 4] = [5.0, 8.0, 10.0, 15.0];
/// Their names.
const GRADE_NAMES: [&str; 5] = ["0-5 %", "5-8 %", "8-10 %", "10-15 %", "over 15 %"];

/// The bounds of the classes of the slope of the ground across a street, in percent: 0-10, 10-20, 20-30, over 30.
const CROSS_BOUNDS: [f64; 3] = [10.0, 20.0, 30.0];
/// Their names.
const CROSS_NAMES: [&str; 4] = ["0-10 %", "10-20 %", "20-30 %", "over 30 %"];

/// The side of a picture from above, in map metres.
const PICTURE_M: f64 = 700.0;
/// Its width in pixels.
const PICTURE_PX: u32 = 1600;
/// The distance between two contour lines of a picture, in metres.
const CONTOUR_M: f64 = 10.0;
/// Every so many contour lines one is drawn darker.
const HEAVY_CONTOUR: f64 = 5.0;

/// The number of the class of `value` among the classes parted by `bounds`.
fn class_of(value: f64, bounds: &[f64]) -> usize {
    bounds.iter().take_while(|bound| value >= **bound).count()
}

/// The `share` percent point of `values`, which are sorted.
fn percent_of(values: &[f64], share: usize) -> f64 {
    let at = values.len().saturating_sub(1) * share / 100;
    values.get(at).copied().unwrap_or(0.0)
}

/// `part` of `all` in percent.
fn share_of(part: usize, all: usize) -> f64 {
    if all == 0 {
        0.0
    } else {
        100.0 * part as f64 / all as f64
    }
}

/// Whether a road is one of the small streets of design 6.6, rule 1: `residential`, `living_street`, `service` and
/// `unclassified`, built 7 m wide.
fn is_small_street(kind: &FeatureKind) -> bool {
    match *kind {
        FeatureKind::Road {
            small_street,
            unclassified,
            ..
        } => small_street || unclassified,
        _ => false,
    }
}

/// The point of the segment `a`-`b` nearest to `p`, and how far it is from `p`.
fn nearest_on_segment(p: Point, a: Point, b: Point) -> (Point, f64) {
    let way = (b.0 - a.0, b.1 - a.1);
    let square = way.0 * way.0 + way.1 * way.1;
    let t = if square > 0.0 {
        (((p.0 - a.0) * way.0 + (p.1 - a.1) * way.1) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let at = (a.0 + way.0 * t, a.1 + way.1 * t);
    (at, (p.0 - at.0).hypot(p.1 - at.1))
}

/// The point `along_m` metres along the polyline `run` from its start, clamped to its ends.
fn point_at(run: &[Point], along_m: f64) -> Point {
    let Some(&first) = run.first() else {
        return (0.0, 0.0);
    };
    let mut left = along_m.max(0.0);
    for pair in run.windows(2) {
        let [a, b] = *pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if left <= length && length > 0.0 {
            let t = left / length;
            return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
        left -= length;
    }
    run.last().copied().unwrap_or(first)
}

/// Where a building touches the street it stands beside.
#[derive(Debug, Clone, Copy)]
struct Foot {
    /// The nearest point of the centre line, in map metres.
    at: Point,
    /// The unit direction of the street there.
    along: Point,
    /// How far the building's middle is from the centre line, in map metres.
    away_m: f64,
    /// The run of the street the point is on.
    run: usize,
    /// How far along that run the point is, in map metres.
    along_run_m: f64,
}

/// A small street as built: the runs of its centre line and half its width.
struct SmallStreet<'a> {
    /// The runs of the centre line as built, in map metres.
    runs: &'a [Vec<Point>],
    /// Half its width, in map metres.
    half_m: f64,
}

/// The nearest point of `street` to `at`; None without a run of two points.
fn foot_on(street: &SmallStreet<'_>, at: Point) -> Option<Foot> {
    let mut best: Option<Foot> = None;
    for (number, run) in street.runs.iter().enumerate() {
        let mut behind = 0.0;
        for pair in run.windows(2) {
            let [a, b] = *pair else { continue };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if length > 0.0 {
                let (point, away_m) = nearest_on_segment(at, a, b);
                let side = ((b.0 - a.0) / length, (b.1 - a.1) / length);
                let along_m = behind + ((point.0 - a.0) * side.0 + (point.1 - a.1) * side.1);
                if away_m.is_finite() && best.as_ref().is_none_or(|was| away_m < was.away_m) {
                    best = Some(Foot {
                        at: point,
                        along: side,
                        away_m,
                        run: number,
                        along_run_m: along_m,
                    });
                }
            }
            behind += length;
        }
    }
    best
}

/// The grade of the street at `foot` over [`GRADE_M`] map metres, in percent.
fn grade_at(map: &Heightmap, runs: &[Vec<Point>], foot: &Foot) -> f64 {
    let Some(run) = runs.get(foot.run) else {
        return 0.0;
    };
    let back = point_at(run, foot.along_run_m - GRADE_M / 2.0);
    let forth = point_at(run, foot.along_run_m + GRADE_M / 2.0);
    let over = (forth.0 - back.0).hypot(forth.1 - back.1);
    if over <= 1e-6 {
        return 0.0;
    }
    let rise = map.sample_game(forth.0, forth.1) - map.sample_game(back.0, back.1);
    (rise / over * 100.0).abs()
}

/// The slope of the ground across the street at `foot`, over [`CROSS_M`] either way, in percent.
fn cross_at(map: &Heightmap, foot: &Foot) -> f64 {
    let out = (-foot.along.1, foot.along.0);
    let at = |way: f64| (foot.at.0 + out.0 * way, foot.at.1 + out.1 * way);
    let (a, b) = (at(-CROSS_M), at(CROSS_M));
    (map.sample_game(b.0, b.1) - map.sample_game(a.0, a.1)).abs() / (2.0 * CROSS_M) * 100.0
}

/// How far the middle of `rect` is from the wall across the unit direction `out`.
fn across_half(rect: &Rect, out: Point) -> f64 {
    let length = rect.along.0.hypot(rect.along.1);
    let (east, north) = if length > 0.0 && length.is_finite() {
        (rect.along.0 / length, rect.along.1 / length)
    } else {
        (1.0, 0.0)
    };
    let along = (east * out.0 + north * out.1).abs();
    let across = (north * out.0 - east * out.1).abs();
    along * rect.half.0.max(0.0) + across * rect.half.1.max(0.0)
}

/// What the heights beside a street came to for one main building of a village or a town.
struct Beside<'a> {
    /// Its index into the sites.
    site: usize,
    /// Its model, as the plan would give it.
    model: &'a BuildingModel,
    /// The runs of the centre line of its street, and half the street's width.
    runs: &'a [Vec<Point>],
    half_m: f64,
    /// Where it touches the street and which side it is on.
    foot: Foot,
    /// The unit direction from the street to the building.
    out: Point,
    /// The turn of its model, chosen once at the nearest setting.
    turn: f64,
    /// The grade of the street at the foot point, in percent.
    grade_pct: f64,
    /// The slope of the ground across the street there, in percent.
    cross_pct: f64,
    /// Whether its outline at its first place lies on another road, a rail bed, water or a lot.
    no_room: bool,
    /// The seat at each of [`SETBACKS_M`].
    seats: Vec<Option<Seat>>,
    /// Why it has none at each of [`SETBACKS_M`]; `None` where it has one.
    why: Vec<Option<NoHeight>>,
    /// Where it would stand, for the pictures.
    rect: Rect,
}

impl<'a> Beside<'a> {
    /// The same building with another model, for the models that may stand in (design 6.5, Ruling 64).
    fn with_model(&self, model: &'a BuildingModel) -> Beside<'a> {
        Beside {
            site: self.site,
            model,
            runs: self.runs,
            half_m: self.half_m,
            foot: self.foot,
            out: self.out,
            turn: self.turn,
            grade_pct: self.grade_pct,
            cross_pct: self.cross_pct,
            no_room: self.no_room,
            seats: Vec::new(),
            why: Vec::new(),
            rect: self.rect,
        }
    }

    /// The first of [`SETBACKS_M`] that gives it a seat, and whether that shapes the ground.
    fn first_seat(&self) -> Option<(usize, bool)> {
        self.seats
            .iter()
            .enumerate()
            .find_map(|(at, seat)| Some((at, seat.as_ref()?.shaped)))
    }

    /// Where its wall stands at `setback` metres from the edge of its street.
    fn at_setback(&self, from: Point, out: Point, setback: f64) -> (Placed<'_>, Rect) {
        let axes = footprint(&self.model.shape, (0.0, 0.0), self.turn);
        let halfway = self.half_m + setback + across_half(&axes, out);
        let centre = (from.0 + out.0 * halfway, from.1 + out.1 * halfway);
        let rect = footprint(&self.model.shape, centre, self.turn);
        (
            Placed {
                model: self.model,
                at: zero_at(&self.model.shape, centre, self.turn),
                yaw: self.turn,
            },
            rect,
        )
    }
}

/// Prints how many buildings of each class have a seat at each setting and at any.
fn seats_by_class(
    title: &str,
    list: &[&Beside<'_>],
    bounds: &[f64],
    names: &[&str],
    value: impl Fn(&Beside<'_>) -> f64,
) {
    let classes = names.len();
    let mut count = vec![0_usize; classes];
    let mut each = vec![vec![0_usize; SETBACKS_M.len()]; classes];
    let mut any = vec![0_usize; classes];
    for beside in list {
        let class = class_of(value(beside), bounds).min(classes.saturating_sub(1));
        if let Some(slot) = count.get_mut(class) {
            *slot += 1;
        }
        for (at, seat) in beside.seats.iter().enumerate() {
            if seat.is_some()
                && let Some(slot) = each.get_mut(class).and_then(|row| row.get_mut(at))
            {
                *slot += 1;
            }
        }
        if beside.first_seat().is_some()
            && let Some(slot) = any.get_mut(class)
        {
            *slot += 1;
        }
    }
    let distances: Vec<String> = SETBACKS_M.iter().map(|d| format!("{d:.0}")).collect();
    println!(
        "{title}: buildings, and the share with a seat at {} m from the edge of the street to the wall, then at any",
        distances.join(", ")
    );
    for (class, name) in names.iter().enumerate() {
        let all = count.get(class).copied().unwrap_or(0);
        let shares: Vec<String> = (0..SETBACKS_M.len())
            .map(|at| {
                let hit = each
                    .get(class)
                    .and_then(|row| row.get(at))
                    .copied()
                    .unwrap_or(0);
                format!("{:3.0}", share_of(hit, all))
            })
            .collect();
        let yes = any.get(class).copied().unwrap_or(0);
        println!(
            "  {name:<10} {all:>6}; seats {}; at any {:3.0} %; none {:3.0} %",
            shares.join(" "),
            share_of(yes, all),
            share_of(all.saturating_sub(yes), all)
        );
    }
}

/// Gives every main building of a village or a town beside a small street its heights at [`SETBACKS_M`] (design
/// 6.8), alone and with the ground held by the roads as built, and counts what that comes to by the grade of the
/// street and by the slope of the ground across it.
#[expect(
    clippy::too_many_lines,
    reason = "a developer tool: one measurement of a whole map, its tables and its pictures"
)]
fn town_heights(dir: &Path, pictures: Option<&Path>) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    eprintln!("reading the roads and the buildings");
    let inputs = inputs(dir, &project, &data, &frame)?;
    eprintln!("building the map");
    let started = Instant::now();
    let stages = Stages {
        small_streets: true,
        water: true,
        keep_surroundings: true,
        ..Stages::NO_PLANTS
    };
    let out = generate_with(dir, &project, &tools, stages, &|_| {})?;
    println!("map built in {:.0} s", started.elapsed().as_secs_f64());
    let around = out.surroundings.as_ref().ok_or("no surroundings")?;
    let sites = &inputs.read.sites;
    let found = groups(sites, &project.scale);
    let all_roles = roles(sites, &found, &project.scale);
    let touches = touching(sites, &found, &all_roles, &project.scale);
    let mut kind_of: Vec<GroupKind> = vec![GroupKind::Single; sites.len()];
    for group in &found {
        for &i in &group.members {
            if let Some(slot) = kind_of.get_mut(i) {
                *slot = group.kind;
            }
        }
    }
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let models = catalog.models();
    let set = ModelSet::new(models);
    let seed = project.buildings.seed;
    let small: BTreeSet<&str> = inputs
        .features
        .iter()
        .filter(|feature| is_small_street(&feature.kind))
        .map(|feature| feature.id.as_str())
        .collect();
    let streets: Vec<SmallStreet<'_>> = around
        .lines
        .iter()
        .filter(|line| line.kind == MapKind::Road && small.contains(line.id.as_str()))
        .map(|line| SmallStreet {
            runs: &line.built,
            half_m: line.half_width_m,
        })
        .collect();
    let mut widths: Vec<f64> = streets.iter().map(|street| street.half_m * 2.0).collect();
    widths.sort_by(f64::total_cmp);
    println!(
        "small streets: {} lines, their width median {:.1} m",
        streets.len(),
        percent_of(&widths, 50)
    );
    let space = Space::new(around, project.map_size_m());
    let fixed = held_ground(&out.heightmap, around);
    let ground = Ground::new(&out.heightmap, &fixed);
    let horizontal = project.scale.horizontal;
    let mut beside: Vec<Beside<'_>> = Vec::new();
    let (mut without_model, mut without_street, mut houses) = (0, 0, 0);
    // what the outlines of the ones without room lie on, by kind
    let mut room_of: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut faults = 0_usize;
    let mut world_clock = Instant::now();
    for (i, site) in sites.iter().enumerate() {
        let kind = kind_of.get(i).copied().unwrap_or(GroupKind::Single);
        if !matches!(kind, GroupKind::Village | GroupKind::Town)
            || all_roles.get(i).copied() != Some(Role::Main)
        {
            continue;
        }
        houses += 1;
        // the nearest small street whose edge is within the reach of the wall
        let room = real_rect(site, &project.scale);
        let mut best: Option<(usize, Foot, f64)> = None;
        for (number, street) in streets.iter().enumerate() {
            let Some(foot) = foot_on(street, site.rect.centre) else {
                continue;
            };
            let wall_to_edge =
                away_from(&room, (foot.at.0 / horizontal, foot.at.1 / horizontal)) - street.half_m;
            if wall_to_edge <= BESIDE_M
                && best
                    .as_ref()
                    .is_none_or(|(_, _, near)| wall_to_edge < *near)
            {
                best = Some((number, foot, wall_to_edge));
            }
        }
        let Some((number, foot, _)) = best else {
            without_street += 1;
            continue;
        };
        let Some(street) = streets.get(number) else {
            continue;
        };
        let category_of = category(
            site,
            kind,
            Role::Main,
            false,
            touches.get(i).copied().unwrap_or(false),
        );
        let standing = Standing {
            group: kind,
            role: Role::Main,
        };
        let Some(model) = provisional(site, category_of, standing, &set, seed) else {
            without_model += 1;
            continue;
        };
        // the side the building really stands on, and its turn: the walls along the street, the door to it
        let across_street = (-foot.along.1, foot.along.0);
        let towards = (
            site.rect.centre.0 - foot.at.0,
            site.rect.centre.1 - foot.at.1,
        );
        let side = if across_street.0 * towards.0 + across_street.1 * towards.1 >= 0.0 {
            across_street
        } else {
            (-across_street.0, -across_street.1)
        };
        let wall = Rect {
            centre: foot.at,
            along: foot.along,
            half: site.rect.half,
        };
        let turn = best_yaw(
            &model.shape,
            foot.at,
            &wall,
            Some((-side.0, -side.1)),
            None,
            &space,
        );
        let mut seats = Vec::with_capacity(SETBACKS_M.len());
        let mut why = Vec::with_capacity(SETBACKS_M.len());
        let mut outlines: Vec<Rect> = Vec::with_capacity(SETBACKS_M.len());
        for setback in SETBACKS_M {
            let (placed, outline) = {
                let axes = footprint(&model.shape, (0.0, 0.0), turn);
                let halfway = street.half_m + setback + across_half(&axes, side);
                let centre = (foot.at.0 + side.0 * halfway, foot.at.1 + side.1 * halfway);
                (
                    Placed {
                        model,
                        at: zero_at(&model.shape, centre, turn),
                        yaw: turn,
                    },
                    footprint(&model.shape, centre, turn),
                )
            };
            outlines.push(outline);
            match ground.seat(&[placed], MOVE_MAX_M) {
                Ok(given) => {
                    seats.push(Some(given));
                    why.push(None);
                }
                Err(reason) => {
                    seats.push(None);
                    why.push(Some(reason));
                }
            }
        }
        // where it stands: at the nearest setting that has a seat, else at the nearest
        let first = seats.iter().position(Option::is_some).unwrap_or_default();
        let rect = outlines.get(first).copied().unwrap_or(Rect {
            centre: foot.at,
            ..wall
        });
        let on_what: BTreeSet<Obstacle> = space
            .bumps(&rect, category_of == Category::RowHouse)
            .into_iter()
            .filter(|(amount, what)| {
                matches!(
                    what,
                    Obstacle::SmallRoad
                        | Obstacle::MainRoad
                        | Obstacle::RailBed
                        | Obstacle::Water
                        | Obstacle::Lot
                ) && *amount > what.distance_m() + 1e-6
            })
            .map(|(_, what)| what)
            .collect();
        let no_room = !on_what.is_empty();
        for what in &on_what {
            let name = match what {
                Obstacle::MainRoad => "a main road",
                Obstacle::RailBed => "a rail bed",
                Obstacle::Water => "water",
                Obstacle::Lot => "a lot",
                _ => "a small road",
            };
            *room_of.entry(name).or_default() += 1;
        }
        // a seat that leaves the ground as it is must be one on the terrain as built
        if let Some(seat) = seats.first().and_then(Option::as_ref).filter(|s| !s.shaped) {
            let placed = Placed {
                model,
                at: zero_at(&model.shape, rect.centre, turn),
                yaw: turn,
            };
            faults += usize::from(check(&out.heightmap, &[placed], seat.zero_m).is_some());
        }
        beside.push(Beside {
            site: i,
            model,
            runs: street.runs,
            half_m: street.half_m,
            foot,
            out: side,
            turn,
            grade_pct: grade_at(&out.heightmap, street.runs, &foot),
            cross_pct: cross_at(&out.heightmap, &foot),
            no_room,
            seats,
            why,
            rect,
        });
        if world_clock.elapsed().as_secs() >= 10 {
            eprintln!("  {} buildings beside a street", beside.len());
            world_clock = Instant::now();
        }
    }
    println!(
        "main buildings of villages and towns: {houses}, beside a small street: {} (no street: {without_street}, \
         no model: {without_model})",
        beside.len()
    );
    let with_room: Vec<&Beside<'_>> = beside.iter().filter(|b| !b.no_room).collect();
    println!(
        "of those without room ({}), the outline lies on: {room_of:?}",
        beside.len() - with_room.len()
    );
    let flat: Vec<&Beside<'_>> = with_room
        .iter()
        .copied()
        .filter(|b| b.grade_pct < 10.0)
        .collect();
    println!(
        "with room: {}, of those beside a street of up to 10 % grade: {}",
        with_room.len(),
        flat.len()
    );
    seats_by_class(
        "all of them, by the grade of the street",
        &beside.iter().collect::<Vec<_>>(),
        &GRADE_BOUNDS,
        &GRADE_NAMES,
        |b| b.grade_pct,
    );
    seats_by_class(
        "those with room, by the grade of the street",
        &with_room,
        &GRADE_BOUNDS,
        &GRADE_NAMES,
        |b| b.grade_pct,
    );
    seats_by_class(
        "those with room, by the slope of the ground across the street",
        &with_room,
        &CROSS_BOUNDS,
        &CROSS_NAMES,
        |b| b.cross_pct,
    );
    let without: Vec<&Beside<'_>> = flat
        .iter()
        .copied()
        .filter(|b| b.first_seat().is_none())
        .collect();
    let refused = without.len();
    println!(
        "seats that leave the ground as it is and that `check` faults on the terrain as built: {faults} of {}",
        beside
            .iter()
            .filter(|b| b
                .seats
                .first()
                .and_then(Option::as_ref)
                .is_some_and(|s| !s.shaped))
            .count()
    );
    println!();
    println!(
        "THE NUMBER: of the {} buildings with room beside a street of up to 10 % grade, {refused} get no height at \
         any setting = {:.1} %",
        flat.len(),
        share_of(refused, flat.len())
    );
    let (mut fixed, mut too_much, mut both) = (0, 0, 0);
    let mut at_nearest = [0_usize; 2];
    for b in &without {
        let has = |what: NoHeight| b.why.iter().flatten().any(|reason| *reason == what);
        match (has(NoHeight::Fixed), has(NoHeight::TooMuchEarth)) {
            (true, true) => both += 1,
            (true, false) => fixed += 1,
            (false, true) => too_much += 1,
            (false, false) => {}
        }
        if let Some(Some(reason)) = b.why.first() {
            let slot = usize::from(*reason == NoHeight::TooMuchEarth);
            if let Some(count) = at_nearest.get_mut(slot) {
                *count += 1;
            }
        }
    }
    println!(
        "  what fails: Fixed at some setting {fixed}, TooMuchEarth at some setting {too_much}, both {both}; at the \
         nearest setting: Fixed {}, TooMuchEarth {}",
        at_nearest.first().copied().unwrap_or(0),
        at_nearest.get(1).copied().unwrap_or(0)
    );
    println!();
    report_refused(&beside, &ground, &set, sites);
    if let Some(pictures) = pictures {
        std::fs::create_dir_all(pictures)?;
        let mut dump = String::from(
            "building\tgrade_pct\tcross_pct\tno_room\tseats\twhy_2m\tfoot_x\tfoot_y\tout_x\tout_y\tturn_deg\
             \tmiddle_x\tmiddle_y\thalf_a\thalf_b\tmodel\thalf_width\troad_grade\troad_cross\troad_side\n",
        );
        for b in &beside {
            let seats: String = b
                .seats
                .iter()
                .map(|seat| match seat {
                    Some(given) if given.shaped => 'S',
                    Some(_) => 'F',
                    None => '-',
                })
                .collect();
            let why = match b.why.first().copied().flatten() {
                Some(NoHeight::Fixed) => "fixed",
                Some(NoHeight::TooMuchEarth) => "too_much_earth",
                None => "seat",
            };
            let (grade, cross, side) = piece_at(&out.pieces, b.foot.at);
            writeln!(
                dump,
                "{}\t{:.2}\t{:.2}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{:.4}\t{:.4}\t{:.2}\t{:.2}\t{:.2}\t{:.2\
                 }\t{:.2}\t{}\t{:.1}\t{grade:.2}\t{cross:.3}\t{side:.2}",
                sites
                    .get(b.site)
                    .map(|site| format!("{:?}", site.id))
                    .unwrap_or_default(),
                b.grade_pct,
                b.cross_pct,
                u8::from(b.no_room),
                seats,
                why,
                b.foot.at.0,
                b.foot.at.1,
                b.out.0,
                b.out.1,
                b.turn.to_degrees(),
                b.rect.centre.0,
                b.rect.centre.1,
                b.rect.half.0,
                b.rect.half.1,
                b.model.path,
                b.half_m,
            )?;
        }
        std::fs::write(pictures.join("town-heights.tsv"), dump)?;
        println!(
            "per building: {}",
            pictures.join("town-heights.tsv").display()
        );
        print_pictures(
            pictures,
            &out.heightmap,
            &streets,
            &beside,
            &found,
            sites,
            &data,
            &frame,
            &project,
        )?;
    }
    Ok(())
}

/// What fails for the buildings without a height (design 6.8, step 4): the earth they would need, and how many stand
/// with one of the models that may stand in, on the other side of the street, or further along it.
fn report_refused(
    beside: &[Beside<'_>],
    ground: &Ground<'_>,
    catalogue: &ModelSet<'_>,
    sites: &[Site],
) {
    let refused: Vec<&Beside<'_>> = beside
        .iter()
        .filter(|b| b.first_seat().is_none() && !b.no_room)
        .collect();
    if refused.is_empty() {
        println!("refused ones: none");
        return;
    }
    let mut earth: Vec<f64> = Vec::new();
    let (mut no_zero, mut stands_in, mut other_side, mut further) = (0, 0, 0, 0);
    for b in &refused {
        // the least earth a setting would need, with the limit lifted
        let mut least: Option<f64> = None;
        for setback in SETBACKS_M {
            let (placed, _) = b.at_setback(b.foot.at, b.out, setback);
            let Ok(given) = ground.seat(&[placed], LIFTED_M) else {
                continue;
            };
            let mut own = ground.clone();
            own.take(&given);
            let (_, report) = own.finish();
            least = Some(least.map_or(report.worst_m, |was: f64| was.min(report.worst_m)));
        }
        match least {
            Some(metres) => earth.push(metres),
            None => no_zero += 1,
        }
        let stands = |placed: Placed<'_>| ground.seat(&[placed], MOVE_MAX_M).is_ok();
        // one of the models that may stand in, at the nearest setting
        let Some(site) = sites.get(b.site) else {
            continue;
        };
        let nearest = SETBACKS_M.first().copied().unwrap_or_default();
        if stand_ins(b.model, &site.rect, false, catalogue)
            .into_iter()
            .any(|model| stands(b.with_model(model).at_setback(b.foot.at, b.out, nearest).0))
        {
            stands_in += 1;
        }
        // the other side of the street
        let (across, _) = b.at_setback(b.foot.at, (-b.out.0, -b.out.1), nearest);
        if stands(across) {
            other_side += 1;
        }
        // up to [`ALONG_TRY_M`] metres further along the street
        let mut along = -ALONG_TRY_M;
        while along <= ALONG_TRY_M {
            let Some(run) = b.runs.get(b.foot.run) else {
                break;
            };
            let from = point_at(run, b.foot.along_run_m + along);
            let (placed, _) = b.at_setback(from, b.out, nearest);
            if stands(placed) {
                further += 1;
                break;
            }
            along += 2.0;
        }
    }
    earth.sort_by(f64::total_cmp);
    println!(
        "the {} refused ones with room: the earth they would need, median {:.2} m, 90 % {:.2} m, over {} m: {}; no \
         zero there at all: {no_zero}",
        refused.len(),
        percent_of(&earth, 50),
        percent_of(&earth, 90),
        MOVE_MAX_M,
        earth.iter().filter(|m| **m > MOVE_MAX_M).count()
    );
    println!(
        "  stand with a model that may stand in: {stands_in}; on the other side of the street: {other_side}; up to \
         {ALONG_TRY_M:.0} m further along it: {further}"
    );
}

/// A building that finds ground as it is.
const FREE_COLOUR: &str = "#17692a";
/// A building whose ground is shaped.
const SHAPED_COLOUR: &str = "#7dc47f";
/// A building without a height beside the street.
const REFUSED_COLOUR: &str = "#d02b2b";
/// A building whose outline lies on another road, a rail bed, water or a lot.
const NO_ROOM_COLOUR: &str = "#b0b0b0";

/// One picture from above: a square of the map around a place.
struct View {
    /// The place it shows.
    name: String,
    /// The middle of the square, in map metres.
    centre: Point,
}

/// `v` as a whole number of pixels, 0 where it is not one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a length in pixels of a picture, far inside u32"
)]
fn narrow_to_u32(v: f64) -> u32 {
    if v.is_finite() && v > 0.0 {
        v as u32
    } else {
        0
    }
}

/// What a picture cannot say in XML as it is.
fn escape(words: &str) -> String {
    words
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The pictures from above of the heights beside the streets: the two places by name and the largest village of the
/// map, each written as SVG and as PNG where a converter is there.
#[expect(
    clippy::too_many_arguments,
    reason = "a developer tool: what the pictures are drawn from"
)]
fn print_pictures(
    dir: &Path,
    map: &Heightmap,
    streets: &[SmallStreet<'_>],
    beside: &[Beside<'_>],
    found: &[Group],
    sites: &[Site],
    data: &OsmData,
    frame: &MapGeo,
    project: &Project,
) -> Result<()> {
    let places = places_of(data, frame, project);
    let horizontal = project.scale.horizontal;
    let mut views: Vec<View> = Vec::new();
    for name in ["Berchtesgaden", "Schönau am Königssee"] {
        match places.iter().find(|place| place.name == name) {
            Some(place) => views.push(View {
                name: place.name.clone(),
                centre: (place.at.0 * horizontal, place.at.1 * horizontal),
            }),
            None => eprintln!("no place called {name} on this map"),
        }
    }
    // the largest village of the map, named by the place in it
    let village = found
        .iter()
        .filter(|group| group.kind == GroupKind::Village)
        .max_by_key(|group| group.members.len());
    if let Some(group) = village {
        let (named, _) = group_places(sites, group, &project.scale, &places);
        let middle = || {
            let members: Vec<Point> = group
                .members
                .iter()
                .filter_map(|&i| sites.get(i))
                .map(|site| site.rect.centre)
                .collect();
            let count = members.len().max(1) as f64;
            let sum = members
                .iter()
                .fold((0.0, 0.0), |(x, y), point| (x + point.0, y + point.1));
            (sum.0 / count, sum.1 / count)
        };
        let centre = named.first().map_or_else(middle, |place| {
            (place.at.0 * horizontal, place.at.1 * horizontal)
        });
        let name = named.first().map_or_else(
            || "the largest village".to_string(),
            |place| place.name.clone(),
        );
        views.push(View { name, centre });
    }
    std::fs::create_dir_all(dir)?;
    for view in &views {
        write_view(dir, view, map, streets, beside)?;
    }
    Ok(())
}

/// Writes one picture: the grey contour lines of the ground, the streets as built with their width, and every main
/// building beside a street at the place of its first height.
#[expect(
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "x and y of a picture, the corners of a rectangle, and every part of one drawing"
)]
fn write_view(
    dir: &Path,
    view: &View,
    map: &Heightmap,
    streets: &[SmallStreet<'_>],
    beside: &[Beside<'_>],
) -> Result<()> {
    let half = PICTURE_M / 2.0;
    let low = (view.centre.0 - half, view.centre.1 - half);
    let high = (view.centre.0 + half, view.centre.1 + half);
    let scale = f64::from(PICTURE_PX) / PICTURE_M;
    let x = |v: f64| (v - low.0) * scale;
    let y = |v: f64| (high.1 - v) * scale;
    let mut svg = String::new();
    writeln!(svg, r#"<?xml version="1.0" encoding="UTF-8"?>"#)?;
    writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{PICTURE_PX}" height="{PICTURE_PX}" viewBox="0 0 {PICTURE_PX} {PICTURE_PX}">"#
    )?;
    writeln!(
        svg,
        r##"<rect width="{PICTURE_PX}" height="{PICTURE_PX}" fill="#ffffff"/>"##
    )?;
    // the ground: contour lines, every fifth one darker
    let (mut thin, mut heavy) = (String::new(), String::new());
    for (a, b, level) in contours(map, low, high, CONTOUR_M) {
        let steps = level / (CONTOUR_M * HEAVY_CONTOUR);
        let dark = (steps - steps.round()).abs() < 1e-6;
        let line = if dark { &mut heavy } else { &mut thin };
        writeln!(
            line,
            "M{:.1} {:.1}L{:.1} {:.1}",
            x(a.0),
            y(a.1),
            x(b.0),
            y(b.1)
        )?;
    }
    for (colour, width, path) in [("#dcdcdc", 0.7, thin), ("#a6a6a6", 1.2, heavy)] {
        writeln!(
            svg,
            r#"<path d="{path}" stroke="{colour}" stroke-width="{width}" fill="none"/>"#
        )?;
    }
    // the streets as built, with their width
    for street in streets {
        for run in street.runs {
            let mut path = String::new();
            for point in run {
                let step = if path.is_empty() { "M" } else { "L" };
                write!(path, "{step}{:.1} {:.1}", x(point.0), y(point.1))?;
            }
            if path.is_empty() {
                continue;
            }
            let width = (2.0 * street.half_m * scale).max(1.0);
            writeln!(
                svg,
                r##"<path d="{path}" stroke="#5f5f5f" stroke-width="{width:.1}" fill="none" stroke-linecap="round"/>"##
            )?;
        }
    }
    // the buildings, at the place of their first height
    let mut legend: BTreeMap<&str, usize> = BTreeMap::new();
    for building in beside {
        let centre = building.rect.centre;
        if centre.0 < low.0 || centre.0 > high.0 || centre.1 < low.1 || centre.1 > high.1 {
            continue;
        }
        let seat = building.first_seat();
        let colour = if building.no_room {
            NO_ROOM_COLOUR
        } else {
            match seat {
                Some((_, true)) => SHAPED_COLOUR,
                Some((_, false)) => FREE_COLOUR,
                None => REFUSED_COLOUR,
            }
        };
        *legend.entry(colour).or_default() += 1;
        let corners: Vec<String> = building
            .rect
            .corners()
            .iter()
            .map(|point| format!("{:.1},{:.1}", x(point.0), y(point.1)))
            .collect();
        writeln!(
            svg,
            r#"<polygon points="{}" fill="{colour}" fill-opacity="0.85" stroke="{colour}" stroke-width="0.8"/>"#,
            corners.join(" ")
        )?;
        if seat.is_none() {
            // a cross, so that a colour-blind reader sees a refusal too
            let [a, b, c, d] = building.rect.corners();
            writeln!(
                svg,
                r##"<path d="M{:.1} {:.1}L{:.1} {:.1}M{:.1} {:.1}L{:.1} {:.1}" stroke="#5c0000" stroke-width="1.6"/>"##,
                x(a.0),
                y(a.1),
                x(c.0),
                y(c.1),
                x(b.0),
                y(b.1),
                x(d.0),
                y(d.1)
            )?;
        }
    }
    // the title, the legend and the scale bar
    writeln!(
        svg,
        r##"<rect x="8" y="6" width="660" height="66" fill="#ffffff" fill-opacity="0.9"/>"##
    )?;
    writeln!(
        svg,
        r##"<text x="18" y="34" font-family="sans-serif" font-size="26" fill="#1a1a1a">{}</text>"##,
        escape(&view.name)
    )?;
    writeln!(
        svg,
        r##"<text x="18" y="60" font-family="sans-serif" font-size="17" fill="#4a4a4a">houses beside a street, at the place of their first height; {PICTURE_M:.0} m a side</text>"##
    )?;
    let lines = [
        (FREE_COLOUR, "a height, the ground as it is"),
        (SHAPED_COLOUR, "a height, the ground shaped"),
        (REFUSED_COLOUR, "no height beside the street, crossed"),
        (
            NO_ROOM_COLOUR,
            "its outline lies on another road, rail, water or lot",
        ),
    ];
    let top = PICTURE_PX.saturating_sub(150);
    writeln!(
        svg,
        r##"<rect x="10" y="{top}" width="760" height="120" fill="#ffffff" stroke="#bbbbbb"/>"##
    )?;
    for (row, (colour, words)) in lines.iter().enumerate() {
        let at = top + 24 + 26 * u32::try_from(row).unwrap_or_default();
        writeln!(
            svg,
            r#"<rect x="22" y="{}" width="18" height="14" fill="{colour}"/>"#,
            at.saturating_sub(13)
        )?;
        let count = legend.get(colour).copied().unwrap_or(0);
        writeln!(
            svg,
            r##"<text x="48" y="{at}" font-family="sans-serif" font-size="16" fill="#1a1a1a">{words}: {count}</text>"##
        )?;
    }
    let bar = 100.0 * scale;
    let (right, bottom) = (PICTURE_PX.saturating_sub(40), PICTURE_PX.saturating_sub(30));
    let start = right.saturating_sub(narrow_to_u32(bar));
    writeln!(
        svg,
        r##"<path d="M{start} {bottom}h{bar:.0}" stroke="#1a1a1a" stroke-width="5"/>"##
    )?;
    writeln!(
        svg,
        r##"<text x="{start}" y="{}" font-family="sans-serif" font-size="16" fill="#1a1a1a">100 m</text>"##,
        bottom.saturating_sub(10)
    )?;
    writeln!(svg, "</svg>")?;
    let safe: String = view
        .name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let file = dir.join(format!("heights-{safe}.svg"));
    std::fs::write(&file, svg)?;
    println!("picture: {}", file.display());
    convert(&file);
    Ok(())
}

/// The PNG of `svg` beside it, with whichever converter is on the machine.
fn convert(svg: &Path) {
    let png = svg.with_extension("png");
    let width = PICTURE_PX.to_string();
    let tries: [(&str, Vec<String>); 2] = [
        (
            "inkscape",
            vec![
                "--export-type=png".to_string(),
                format!("--export-filename={}", png.display()),
                format!("--export-width={width}"),
                svg.display().to_string(),
            ],
        ),
        (
            "magick",
            vec![
                svg.display().to_string(),
                "-resize".to_string(),
                format!("{width}x"),
                png.display().to_string(),
            ],
        ),
    ];
    for (tool, arguments) in tries {
        match std::process::Command::new(tool).args(&arguments).status() {
            Ok(status) if status.success() => {
                println!("picture: {} (by {tool})", png.display());
                return;
            }
            Ok(_) => eprintln!("{tool} did not write {}", png.display()),
            Err(error) => eprintln!("no {tool}: {error}"),
        }
    }
    eprintln!("no converter for the PNG: install rsvg-convert, inkscape or magick");
}

/// The contour lines of `map` in the square `low`..`high`, at multiples of `step_m`: the two ends of each segment
/// and the height of its line, in map metres.
#[expect(clippy::many_single_char_names, reason = "x and y are a grid")]
fn contours(map: &Heightmap, low: Point, high: Point, step_m: f64) -> Vec<(Point, Point, f64)> {
    let cell = f64::from(map.cell_m).max(1e-3);
    let mut out = Vec::new();
    let mut x = (low.0 / cell).floor() * cell;
    while x < high.0 {
        let mut y = (low.1 / cell).floor() * cell;
        while y < high.1 {
            let corners = [(x, y), (x + cell, y), (x + cell, y + cell), (x, y + cell)];
            let heights = corners.map(|(cx, cy)| map.sample_game(cx, cy));
            let under = heights.iter().copied().fold(f64::INFINITY, f64::min);
            let over = heights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if under.is_finite() && over.is_finite() {
                let mut level = (under / step_m).floor() + 1.0;
                let last = (over / step_m).floor();
                while level <= last {
                    let z = level * step_m;
                    let mut points = Vec::new();
                    for k in 0..4 {
                        let (a, b) = (
                            heights.get(k).copied().unwrap_or(z),
                            heights.get((k + 1) % 4).copied().unwrap_or(z),
                        );
                        if (a < z) != (b < z) && (b - a).abs() > 0.0 {
                            let t = (z - a) / (b - a);
                            let from = corners.get(k).copied().unwrap_or((x, y));
                            let to = corners.get((k + 1) % 4).copied().unwrap_or((x, y));
                            points
                                .push((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
                        }
                    }
                    for pair in points.chunks(2) {
                        if let [a, b] = pair {
                            out.push((*a, *b, z));
                        }
                    }
                    level += 1.0;
                }
            }
            y += cell;
        }
        x += cell;
    }
    out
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
    fn the_classes_of_a_slope_part_where_their_bounds_are() {
        assert_eq!(class_of(0.0, &GRADE_BOUNDS), 0);
        assert_eq!(class_of(4.9, &GRADE_BOUNDS), 0);
        assert_eq!(class_of(5.0, &GRADE_BOUNDS), 1);
        assert_eq!(class_of(9.99, &GRADE_BOUNDS), 2);
        assert_eq!(class_of(10.0, &GRADE_BOUNDS), 3);
        assert_eq!(class_of(40.0, &GRADE_BOUNDS), 4);
        assert_eq!(class_of(9.0, &CROSS_BOUNDS), 0);
        assert_eq!(class_of(40.0, &CROSS_BOUNDS), 3);
    }

    #[test]
    fn the_foot_point_is_the_nearest_one_of_the_street_as_built() {
        // a street that goes east and then north
        let runs: Vec<Vec<Point>> = vec![vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)]];
        let street = SmallStreet {
            runs: &runs,
            half_m: 3.5,
        };
        let foot = foot_on(&street, (40.0, -10.0)).expect("a foot point");
        assert!((foot.at.0 - 40.0).abs() < 1e-9, "{:?}", foot.at);
        assert!(foot.at.1.abs() < 1e-9, "{:?}", foot.at);
        assert!((foot.away_m - 10.0).abs() < 1e-9);
        assert!((foot.along.0 - 1.0).abs() < 1e-9 && foot.along.1.abs() < 1e-9);
        assert!((foot.along_run_m - 40.0).abs() < 1e-9);
        // beyond the bend it is the second leg, counted along the whole run
        let foot = foot_on(&street, (110.0, 50.0)).expect("a foot point");
        assert!((foot.at.0 - 100.0).abs() < 1e-9 && (foot.at.1 - 50.0).abs() < 1e-9);
        assert!((foot.along_run_m - 150.0).abs() < 1e-9);
        assert!(foot.along.1 > 0.99);
        // walking along the run, clamped to its ends
        let there = point_at(&runs[0], foot.along_run_m + 20.0);
        assert!((there.1 - 70.0).abs() < 1e-9);
        assert!(point_at(&runs[0], -5.0).0.abs() < 1e-9);
        assert!((point_at(&runs[0], 1e6).1 - 100.0).abs() < 1e-9);
    }

    #[test]
    fn a_wall_is_half_the_side_of_its_model_away() {
        // a model 20 by 8 m whose long side runs east
        let rect = Rect {
            centre: (0.0, 0.0),
            along: (1.0, 0.0),
            half: (10.0, 4.0),
        };
        assert!((across_half(&rect, (0.0, 1.0)) - 4.0).abs() < 1e-9);
        assert!((across_half(&rect, (1.0, 0.0)) - 10.0).abs() < 1e-9);
        // turned a quarter, so that its long side runs north: only its short side is across the east
        let quarter = Rect {
            along: (0.0, 1.0),
            ..rect
        };
        assert!((across_half(&quarter, (1.0, 0.0)) - 4.0).abs() < 1e-9);
        assert!((across_half(&quarter, (0.0, 1.0)) - 10.0).abs() < 1e-9);
    }

    #[test]
    fn a_place_counts_for_a_group_inside_its_hull_or_near_a_building() {
        let ring: Vec<Point> = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert!(inside(&ring, (5.0, 5.0)));
        assert!(!inside(&ring, (15.0, 5.0)));
        assert!(!inside(&ring, (-1.0, 5.0)));
        let rect = Rect {
            centre: (100.0, 100.0),
            along: (1.0, 0.0),
            half: (10.0, 4.0),
        };
        assert!(away_from(&rect, (100.0, 100.0)).abs() < 1e-9);
        assert!(away_from(&rect, (110.0, 104.0)).abs() < 1e-9);
        assert!((away_from(&rect, (120.0, 100.0)) - 10.0).abs() < 1e-9);
        // 3 m beyond the wall east and 5 m beyond it north
        assert!((away_from(&rect, (113.0, 109.0)) - 3.0_f64.hypot(5.0)).abs() < 1e-9);
    }

    #[test]
    fn the_contours_of_a_slope_run_across_it() {
        // a ground that rises to the north by 2.5 m in every cell of 2 m
        let mut h = Vec::new();
        for row in 0..5_u32 {
            for _col in 0..5_u32 {
                h.push(row as f32 * 2.5);
            }
        }
        let map = Heightmap {
            size: 5,
            cell_m: 2.0,
            h,
        };
        let lines = contours(&map, (0.0, 0.0), (8.0, 8.0), 2.0);
        assert!(!lines.is_empty());
        for (a, b, level) in &lines {
            assert!(
                (a.1 - b.1).abs() < 1e-6,
                "a contour runs east-west: {a:?} {b:?}"
            );
            let steps = level / 2.0;
            assert!((steps - steps.round()).abs() < 1e-9, "{level}");
        }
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

/// A building that wants a place beside a street: what it stands as, its foot point and what the row needs of it.
struct Wanted<'a> {
    /// The side of the street it belongs to.
    side: SideId,
    /// The model of the plan, or the parts of a palace, which is one item with its parts already.
    built: Built<'a>,
    /// Its building, for the ground it stands on.
    site: usize,
    /// How far along its stretch it wants to stand.
    along_m: f64,
    /// In reality from its wall to the edge of the road.
    away_m: f64,
    /// The real building as it stands.
    wall: Rect,
    /// How important it is.
    worth: f64,
    /// A house made to stand wall to wall.
    row_house: bool,
    /// A landmark.
    landmark: bool,
    /// The village or town it belongs to, as an index into the places of the map.
    place: usize,
}

impl<'a> Wanted<'a> {
    /// The model it stands as; `None` for a palace, which the houses of a side are no part of.
    fn model(&self) -> Option<&'a BuildingModel> {
        match &self.built {
            Built::Model(model) => Some(model),
            Built::Palace(_) => None,
        }
    }

    /// The outline and the size of what it stands as.
    fn shape(&self) -> Option<Shape> {
        self.built.shape()
    }
}

/// What the choice of a group of a village or a town needs, as `sides` measures it.
struct RowChoice<'a> {
    sites: &'a [Site],
    /// The scale of the map, for the parts of a palace.
    scale: &'a Scale,
    assigned: &'a [Role],
    beside: &'a [Option<SideFoot>],
    touches: &'a [bool],
    set: &'a ModelSet<'a>,
    side_len: &'a BTreeMap<SideId, f64>,
    density: f64,
    seed: u64,
}

/// The chosen houses of one group that belong to a side of a street — the main buildings and landmarks, as [`choose`] and
/// [`settle`] keep them, with the model of the plan — and how many of them have no model of the catalogue.
fn wanted_of<'a>(group: &Group, choice: &RowChoice<'a>) -> (Vec<Wanted<'a>>, usize) {
    let mut cands: Vec<Candidate> = Vec::new();
    let mut models: Vec<Option<&'a BuildingModel>> = Vec::new();
    let mut kinds: Vec<Category> = Vec::new();
    for &i in &group.members {
        let (Some(site), Some(role)) = (choice.sites.get(i), choice.assigned.get(i)) else {
            continue;
        };
        let standing = Standing {
            group: group.kind,
            role: *role,
        };
        let touch = choice.touches.get(i).copied().unwrap_or(false);
        let kind = category(site, group.kind, *role, false, touch);
        let model = provisional(site, kind, standing, choice.set, choice.seed);
        let rect = model.map_or(site.rect, |model| model.shape.rect);
        cands.push(Candidate {
            site: i,
            role: *role,
            wanted: false,
            outline: Rect {
                centre: site.rect.centre,
                along: site.rect.along,
                half: rect.half,
            },
            front_m: 2.0 * rect.half.0.max(rect.half.1),
            foot: if *role == Role::Outbuilding {
                None
            } else {
                choice.beside.get(i).and_then(Option::clone)
            },
        });
        models.push(model);
        kinds.push(kind);
    }
    let ground = built_up_m2(choice.sites, &group.members, &|_| false);
    let budget = choice.density * ground;
    let mut keeps = choose(&cands, choice.sites, budget, choice.side_len, MIN_GAP_M);
    settle(
        &mut keeps,
        &cands,
        choice.sites,
        budget,
        choice.side_len,
        MIN_GAP_M,
    );
    let mut out = Vec::new();
    let mut no_model = 0_usize;
    for (at, cand) in cands.iter().enumerate() {
        if !keeps.get(at).copied().unwrap_or(false) || cand.role == Role::Outbuilding {
            continue;
        }
        let (Some(foot), Some(site)) = (cand.foot.as_ref(), choice.sites.get(cand.site)) else {
            continue;
        };
        let kind = kinds.get(at).copied().unwrap_or(Category::House);
        let built = match models.get(at).copied().flatten() {
            Some(model) => Built::Model(model),
            // a palace is no model of the catalogue: it stands as its parts, and as one item with them
            None if kind == Category::Palace => {
                let parts = palace(site, choice.scale, choice.set);
                if parts.is_empty() {
                    no_model += 1;
                    continue;
                }
                Built::Palace(parts)
            }
            None => {
                no_model += 1;
                continue;
            }
        };
        out.push(Wanted {
            side: foot.side.clone(),
            built,
            site: cand.site,
            along_m: foot.along_m,
            away_m: foot.away_m,
            wall: site.rect,
            worth: worth(site.area_m2, cand.role == Role::Landmark, false),
            row_house: kind == Category::RowHouse,
            landmark: cand.role == Role::Landmark,
            place: 0,
        });
    }
    (out, no_model)
}

/// The way a house of a street found its place, for the figures of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Where the row put it, with the model it was chosen as.
    ByRow,
    /// Another place along the street, with the model it was chosen as.
    ByPlace,
    /// Another model, where the ground refused that one.
    ByModel,
    /// No place for want of room.
    Room,
    /// No place for want of ground.
    Ground,
}

/// What a side of a street made of its houses.
#[derive(Default)]
struct SideTally {
    /// The houses that the row alone gave a place in the room as it is.
    row_places: usize,
    by_row: usize,
    by_place: usize,
    by_model: usize,
    room: usize,
    ground: usize,
}

/// What became of the landmarks of the map.
#[derive(Default)]
struct LandmarkTally {
    stand: usize,
    own_side: usize,
    across: usize,
    smaller: usize,
    room: usize,
    ground: usize,
}

/// What became of the palaces of the map: one item each, placed as its parts.
#[derive(Default)]
struct PalaceTally {
    /// How many want a place beside a street.
    wanted: usize,
    stand: usize,
    room: usize,
    ground: usize,
}

/// One part of a building that stands: its model, its rectangle and the ground before its entrances.
struct StoodPart<'a> {
    model: &'a BuildingModel,
    centre: Point,
    yaw: f64,
    rect: Rect,
    doors: Vec<Rect>,
}

/// A building where it stands, for the check of the whole run: one part for a model, all of them for a palace.
struct StoodHouse<'a> {
    parts: Vec<StoodPart<'a>>,
    seat: Seat,
}

impl<'a> StoodHouse<'a> {
    /// `standing` at `centre` turned by `yaw`, with the height the ground gives it.
    fn of(standing: &Built<'a>, centre: Point, yaw: f64, seat: &Seat) -> Self {
        let parts = standing
            .placed(centre, yaw)
            .into_iter()
            .map(|part| {
                let middle = centre_at(&part.model.shape, part.at, part.yaw);
                StoodPart {
                    model: part.model,
                    centre: middle,
                    yaw: part.yaw,
                    rect: footprint(&part.model.shape, middle, part.yaw),
                    doors: fronts(&part.model.shape, middle, part.yaw),
                }
            })
            .collect();
        StoodHouse {
            parts,
            seat: seat.clone(),
        }
    }
}

/// What the rows and the points of interest of the map took, for the figures of the run.
#[derive(Default)]
struct RowFigures<'a> {
    sides: usize,
    no_front: usize,
    gone: usize,
    houses: SideTally,
    landmarks: LandmarkTally,
    palaces: PalaceTally,
    /// How far the houses that the row had put and the ground refused moved from there, in map metres.
    moves: Vec<f64>,
    /// The houses that stood, for the check.
    stood: Vec<StoodHouse<'a>>,
    /// The houses and the points of interest of the places of the map, by the index of the place.
    places: Vec<PlaceRow>,
}

/// The figures of the houses beside the streets of villages and towns and of the points of interest (design 6.7, step 2,
/// and 6.8, Task 19b): it builds the map as `place` does, so that the fronts are the roads the build made, and places the
/// groups of villages and towns in the order of their lowest id — first the landmarks of a group with [`place_group`],
/// then the houses of its street sides, main roads first, each front made anew on the room as it then is.
#[expect(
    clippy::too_many_lines,
    reason = "the figures of the rows and of the points of interest of one map, from the build to the check"
)]
fn rows_of(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let inputs = inputs(dir, &project, &data, &frame)?;
    let scale = &project.scale;
    let sites = &inputs.read.sites;
    let found = groups(sites, scale);
    let assigned = roles(sites, &found, scale);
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
    let set = ModelSet::new(models);
    let touches = touching(sites, &found, &assigned, scale);
    // rule 5 of 6.6 first, as the build does: the sides are those of the roads it leaves
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let (lots, _) = areas(&land_from(&data, frame.window(100.0)?), &frame);
    let roads = split_rails(&inputs.graph).0;
    let landmarks: Vec<SideId> = feet(sites, &found, &assigned, &roads, scale)
        .iter()
        .zip(&assigned)
        .filter(|(_, role)| **role == Role::Landmark)
        .filter_map(|(foot, _)| foot.as_ref().map(|foot| foot.side.clone()))
        .collect();
    let served = Served {
        sites,
        groups: &found,
        chosen: &[],
        classes: &inputs.classes,
        scale,
    };
    let untouched = exempt(&lots, cell_m);
    let mut changes = RoadChanges::default();
    let count = narrow_blocks(
        &inputs.graph,
        &inputs.features,
        &served,
        &lots,
        &landmarks,
        &untouched,
        &mut changes,
    );
    let after = apply(&inputs.graph, &changes);
    println!(
        "rule 5 of 6.6: {} blocks, {} too narrow, {} stretches change; the sides are those of {} stretches",
        count.blocks,
        count.narrow,
        changes.stretches.len(),
        after.stretches.len()
    );
    let beside = feet(sites, &found, &assigned, &after, scale);
    let side_len = side_lengths(&after);
    let choice = RowChoice {
        sites,
        scale,
        assigned: &assigned,
        beside: &beside,
        touches: &touches,
        set: &set,
        side_len: &side_len,
        density: project.buildings.density,
        seed: project.buildings.seed,
    };
    let mut wanted: Vec<Wanted<'_>> = Vec::new();
    let mut places: Vec<&Group> = Vec::new();
    let mut no_model = 0_usize;
    for group in &found {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let (mut houses, without) = wanted_of(group, &choice);
        no_model += without;
        for one in &mut houses {
            one.place = places.len();
        }
        places.push(group);
        wanted.extend(houses);
    }
    println!(
        "villages and towns: {}; houses that want a place beside a street: {} ({} landmarks), {no_model} of the chosen without a model of the catalogue",
        places.len(),
        wanted.len(),
        wanted.iter().filter(|one| one.landmark).count()
    );
    let followers = Followers::new(around);
    let fixed = held_ground(&out.heightmap, around);
    let mut space = Space::new(around, project.map_size_m());
    let mut ground = Ground::new(&out.heightmap, &fixed);
    let started = Instant::now();
    let mut figures: RowFigures<'_> = RowFigures {
        places: vec![PlaceRow::default(); places.len()],
        ..RowFigures::default()
    };
    for one in &wanted {
        let Some(row) = figures.places.get_mut(one.place) else {
            continue;
        };
        // a palace has no model of the catalogue and goes with the points of interest, not with the houses of a side
        if one.landmark || one.model().is_none() {
            row.marks_wanted += 1;
        } else {
            row.wanted += 1;
        }
    }
    figures.palaces.wanted = wanted.iter().filter(|one| one.model().is_none()).count();
    // the groups in the order of their lowest id
    let order = places_by_id(&places, sites);
    // 1. the points of interest and the palaces of every group first: a house of an early group must not take the ground
    // of a church of a later one
    for &at in &order {
        place_marks(
            &wanted,
            at,
            Around {
                graph: &after,
                followers: &followers,
                map: around,
            },
            &mut space,
            &mut ground,
            &set,
            &mut figures,
            sites,
        );
    }
    // 2. then the houses of the sides of every group, main roads first and then by their side
    for &at in &order {
        place_sides(
            &wanted,
            at,
            Around {
                graph: &after,
                followers: &followers,
                map: around,
            },
            &mut space,
            &mut ground,
            &set,
            &mut figures,
        );
    }
    let took_s = started.elapsed().as_secs_f64();
    let (done, earth) = ground.finish();
    let (overlaps, doors_blocked, hanging, buried, no_data) = check_stood(&done, &figures.stood);
    print_rows(&figures, &wanted, &places, sites);
    println!(
        "  the check of all of them: {overlaps} overlaps, {doors_blocked} doors blocked, {hanging} hanging, {buried} buried, {no_data} without data (0 expected)"
    );
    println!(
        "  the earth: {} pads, {:.2} m the worst; the time of all of it without the map build: {took_s:.3} s",
        earth.pads, earth.worst_m
    );
    Ok(())
}

/// What the placement of one place needs beyond the room and the ground: the roads as built, the followers of the ways
/// and the surroundings of the map.
#[derive(Clone, Copy)]
struct Around<'a> {
    graph: &'a RoadGraph,
    followers: &'a Followers,
    map: &'a Surroundings,
}

/// The places of the map by the lowest OpenStreetMap id of their members, as the stage goes through them.
fn places_by_id(places: &[&Group], sites: &[Site]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..places.len()).collect();
    order.sort_by_key(|&g| {
        places.get(g).and_then(|group| {
            group
                .members
                .iter()
                .filter_map(|&i| sites.get(i).map(|site| site.id))
                .min()
        })
    });
    order
}

/// What became of one building of the first pass, to count it where it belongs.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    /// A point of interest.
    Landmark,
    /// A palace, which is one item with its parts.
    Palace,
}

/// The points of interest and the palaces of the place `at`, in one [`place_group`] call, so that they keep each
/// other's ground and the ground of the houses that come after them.
#[expect(
    clippy::too_many_arguments,
    reason = "the room, the ground and the figures of one pass of the run"
)]
fn place_marks<'a>(
    wanted: &[Wanted<'a>],
    at: usize,
    ways: Around<'_>,
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
    figures: &mut RowFigures<'a>,
    sites: &[Site],
) {
    let mut items: Vec<GroupItem<'a>> = Vec::new();
    let mut marks: Vec<Mark> = Vec::new();
    for one in wanted
        .iter()
        .filter(|one| one.place == at && (one.landmark || one.model().is_none()))
    {
        let Some(site) = sites.get(one.site) else {
            continue;
        };
        let Some(shape) = one.shape() else {
            continue;
        };
        // it stays beside its street where the road was moved
        let moved = landmark_move(&one.side, one.along_m, ways.graph, ways.followers, space)
            .unwrap_or_default();
        let centre = (site.rect.centre.0 + moved.0, site.rect.centre.1 + moved.1);
        let road = way_to_road(ways.map, centre);
        let yaw = best_yaw(&shape, centre, &site.rect, road, None, space);
        items.push(GroupItem {
            item: Item {
                site: one.site,
                wish: footprint(&shape, centre, yaw),
                reach_m: REACH_M,
                worth: one.worth,
                row_house: false,
            },
            wall: site.rect,
            road,
            yard: None,
            built: one.built.clone(),
            max_move_m: if one.landmark {
                MOVE_MAX_LANDMARK_M
            } else {
                MOVE_MAX_M
            },
            landmark: one.landmark,
            yaw,
        });
        // a palace is counted as one, not as the landmark it may be as well
        marks.push(if one.model().is_some() {
            Mark::Landmark
        } else {
            Mark::Palace
        });
    }
    if items.is_empty() {
        return;
    }
    let built_marks = place_group(&items, space, ground, set);
    for ((one, build), mark) in items.iter().zip(&built_marks).zip(&marks) {
        match mark {
            Mark::Landmark => {
                let tally = &mut figures.landmarks;
                match build {
                    Build::Stands { centre, .. } => {
                        tally.stand += 1;
                        let across = space.crosses_road(one.item.wish.centre, *centre);
                        tally.across += usize::from(across);
                        tally.own_side += usize::from(!across);
                        tally.smaller += usize::from(build_model(build) != one.built.path());
                    }
                    Build::Dropped(NoPlace::Room) => tally.room += 1,
                    Build::Dropped(NoPlace::Ground) => tally.ground += 1,
                }
            }
            Mark::Palace => {
                let tally = &mut figures.palaces;
                match build {
                    Build::Stands { .. } => tally.stand += 1,
                    Build::Dropped(NoPlace::Room) => tally.room += 1,
                    Build::Dropped(NoPlace::Ground) => tally.ground += 1,
                }
            }
        }
        match build {
            Build::Stands {
                standing,
                centre,
                yaw,
                seat,
            } => {
                if let Some(row) = figures.places.get_mut(at) {
                    row.marks_stand += 1;
                }
                figures
                    .stood
                    .push(StoodHouse::of(standing, *centre, *yaw, seat));
            }
            Build::Dropped(_) => {}
        }
    }
}

/// The houses of the sides of the place `at`, main roads first and then by their side: each front made anew on the room
/// as it then is.
fn place_sides<'a>(
    wanted: &[Wanted<'a>],
    at: usize,
    ways: Around<'_>,
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
    figures: &mut RowFigures<'a>,
) {
    let mut by_side: BTreeMap<SideId, Vec<usize>> = BTreeMap::new();
    for (i, one) in wanted.iter().enumerate() {
        if one.place != at || one.landmark || one.model().is_none() {
            continue;
        }
        by_side.entry(one.side.clone()).or_default().push(i);
    }
    let mut streets: Vec<&SideId> = by_side.keys().collect();
    streets.sort_by(|a, b| {
        let main = |side: &SideId| {
            ways.graph
                .stretches
                .iter()
                .find(|stretch| stretch.id == side.stretch)
                .is_some_and(|stretch| {
                    matches!(stretch.family, Family::Asf1 | Family::Asf2)
                        || stretch.family.width_m() >= 8.0
                })
        };
        main(b).cmp(&main(a)).then_with(|| a.cmp(b))
    });
    for side in streets {
        let Some(list) = by_side.get(side) else {
            continue;
        };
        figures.sides += 1;
        place_one_side(wanted, at, side, list, ways, space, ground, set, figures);
    }
}

/// The houses of one side of a street of the place `at`, from the room as it is now: each front made anew, then the row
/// and the places along it.
#[expect(
    clippy::too_many_arguments,
    reason = "the room, the ground and the figures of one side of a street"
)]
#[expect(
    clippy::too_many_lines,
    reason = "one side of a street: the front, the row, and what each house made of it"
)]
fn place_one_side<'a>(
    wanted: &[Wanted<'a>],
    at: usize,
    side: &SideId,
    list: &[usize],
    ways: Around<'_>,
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
    figures: &mut RowFigures<'a>,
) {
    let Some(stretch) = ways
        .graph
        .stretches
        .iter()
        .find(|one| one.id == side.stretch)
    else {
        figures.gone += 1;
        return;
    };
    let Some(front) = front(side, stretch, ways.followers, space) else {
        figures.no_front += 1;
        return;
    };
    let mut houses: Vec<SideHouse<'_>> = Vec::new();
    for &i in list {
        let Some(one) = wanted.get(i) else {
            continue;
        };
        let Some(model) = one.model() else {
            continue;
        };
        houses.push(SideHouse {
            house: HouseWish {
                along_m: one.along_m,
                away_m: one.away_m,
                wall: one.wall,
                worth: one.worth,
                row_house: one.row_house,
            },
            model,
            max_move_m: MOVE_MAX_M,
        });
    }
    // where the row alone would put them, to say how each found its place
    let as_row: Vec<RowHouse<'_>> = houses
        .iter()
        .map(|one| RowHouse {
            shape: &one.model.shape,
            along_m: one.house.along_m,
            away_m: one.house.away_m,
            wall: one.house.wall,
            worth: one.house.worth,
            row_house: one.house.row_house,
        })
        .collect();
    let by_row = place_row(&as_row, &front, space);
    let built_houses = place_side(&houses, &front, space, ground, set);
    figures.houses.row_places += by_row.iter().filter(|one| one.is_ok()).count();
    for (k, build) in built_houses.iter().enumerate() {
        let Some(one) = houses.get(k) else {
            continue;
        };
        let stand = by_row.get(k).and_then(|one| one.as_ref().ok());
        let way = match build {
            Build::Stands { centre, .. } => {
                let same_model = build_model(build) == one.model.path;
                match stand {
                    Some(stand)
                        if same_model
                            && (centre.0 - stand.centre.0).abs() < 1e-6
                            && (centre.1 - stand.centre.1).abs() < 1e-6 =>
                    {
                        Way::ByRow
                    }
                    _ if same_model => Way::ByPlace,
                    _ => Way::ByModel,
                }
            }
            Build::Dropped(NoPlace::Room) => Way::Room,
            Build::Dropped(NoPlace::Ground) => Way::Ground,
        };
        match way {
            Way::ByRow | Way::ByPlace | Way::ByModel => {
                let tally = &mut figures.houses;
                match way {
                    Way::ByRow => tally.by_row += 1,
                    Way::ByPlace => tally.by_place += 1,
                    _ => tally.by_model += 1,
                }
                if let Some(row) = figures.places.get_mut(at) {
                    row.stand += 1;
                }
                // how far it moved from where the row put it, where the row had a place for it
                if let (Some(stand), Some(centre)) = (stand, stood_centre(build))
                    && way != Way::ByRow
                {
                    figures
                        .moves
                        .push((centre.0 - stand.centre.0).hypot(centre.1 - stand.centre.1));
                }
                if let Build::Stands {
                    standing,
                    centre,
                    yaw,
                    seat,
                } = build
                {
                    figures
                        .stood
                        .push(StoodHouse::of(standing, *centre, *yaw, seat));
                }
            }
            Way::Room => figures.houses.room += 1,
            Way::Ground => figures.houses.ground += 1,
        }
    }
}

/// The check of everything that stands: no overlap beyond what the room leaves itself ([`LEFT_M`]), no door blocked,
/// nothing hanging and nothing buried. A palace is looked at with all its parts.
fn check_stood(done: &Heightmap, stood: &[StoodHouse<'_>]) -> (usize, usize, usize, usize, usize) {
    let (mut overlaps, mut doors_blocked) = (0, 0);
    let (mut hanging, mut buried, mut no_data) = (0, 0, 0);
    for (i, one) in stood.iter().enumerate() {
        for part in &one.parts {
            for other in stood.iter().skip(i.saturating_add(1)) {
                for theirs in &other.parts {
                    // the room leaves itself up to `LEFT_M`, so a sliver of that width is no overlap
                    if push(&part.rect, &theirs.rect, -LEFT_M).is_some() {
                        overlaps += 1;
                    }
                    // the ground before a door of one is not under the other, either way round
                    doors_blocked += part
                        .doors
                        .iter()
                        .filter(|door| push(door, &theirs.rect, 0.0).is_some())
                        .count();
                    doors_blocked += theirs
                        .doors
                        .iter()
                        .filter(|door| push(door, &part.rect, 0.0).is_some())
                        .count();
                }
            }
        }
        // nothing hanging and nothing buried, with every part of the building and the height its own seat gives it
        let placed: Vec<Placed<'_>> = one
            .parts
            .iter()
            .map(|part| Placed {
                model: part.model,
                at: zero_at(&part.model.shape, part.centre, part.yaw),
                yaw: part.yaw,
            })
            .collect();
        match check(done, &placed, one.seat.zero_m) {
            Some(GroundFault::Hanging { .. }) => hanging += 1,
            Some(GroundFault::Buried { .. }) => buried += 1,
            Some(GroundFault::NoData) => no_data += 1,
            None => {}
        }
    }
    (overlaps, doors_blocked, hanging, buried, no_data)
}

/// Where a house that stands has its middle.
fn stood_centre(build: &Build<'_>) -> Option<Point> {
    match build {
        Build::Stands { centre, .. } => Some(*centre),
        Build::Dropped(_) => None,
    }
}

/// The model that stands of a house of a side, or the first of the parts of a palace.
fn build_model<'a>(build: &'a Build<'_>) -> &'a str {
    match build {
        Build::Stands { standing, .. } => match standing {
            Built::Model(model) => model.path.as_str(),
            Built::Palace(_) => "",
        },
        Build::Dropped(_) => "",
    }
}

/// How far the road of `side` was moved at the foot `along_m`, or nothing where that side has no front or nothing was
/// built of it.
fn landmark_move(
    side: &SideId,
    along_m: f64,
    graph: &RoadGraph,
    followers: &Followers,
    space: &Space,
) -> Option<Point> {
    let stretch = graph.stretches.iter().find(|one| one.id == side.stretch)?;
    let front = front(side, stretch, followers, space)?;
    front.moved(along_m)
}

/// What one place of the map made of its houses and of its points of interest.
#[derive(Default, Clone)]
struct PlaceRow {
    /// The buildings of the place, chosen or not.
    buildings: usize,
    /// The houses that want a place beside a street, and those that stand.
    wanted: usize,
    stand: usize,
    /// The points of interest of the place, and those that stand.
    marks_wanted: usize,
    marks_stand: usize,
}

/// The figures of the whole run, with the ten largest places of the map.
fn print_rows(
    figures: &RowFigures<'_>,
    wanted: &[Wanted<'_>],
    places: &[&Group],
    all_sites: &[Site],
) {
    println!(
        "\nthe sides of the streets of the villages and towns (design 6.7, step 2, and 6.8): {} sides with houses, {} of them without a front, {} on a stretch that went",
        figures.sides, figures.no_front, figures.gone
    );
    let houses = &figures.houses;
    let laid = houses.by_row + houses.by_place + houses.by_model;
    println!(
        "  houses that want a place beside a street: {} ({} landmarks); the row alone gives {} of them a place in the room as it is; that stand: {laid}, by the row alone {}, at another place along the street {}, with another model {}",
        wanted.iter().filter(|one| !one.landmark).count(),
        wanted.iter().filter(|one| one.landmark).count(),
        houses.row_places,
        houses.by_row,
        houses.by_place,
        houses.by_model
    );
    println!(
        "  houses dropped: for the room {}, for the ground {}",
        houses.room, houses.ground
    );
    let mut moves = figures.moves.clone();
    moves.sort_by(f64::total_cmp);
    println!(
        "  the move along the street, of the houses the row had put and the ground refused: {} of them, median {:.1} m, 90 % {:.1} m, most {:.1} m",
        moves.len(),
        nearest_rank(&moves, 50),
        nearest_rank(&moves, 90),
        moves.last().copied().unwrap_or_default()
    );
    let marks = &figures.landmarks;
    println!(
        "  points of interest that stand: {} of {}; on their own side {}, across a road {}; with a smaller model {}; dropped for the room {}, for the ground {}",
        marks.stand,
        marks.stand + marks.room + marks.ground,
        marks.own_side,
        marks.across,
        marks.smaller,
        marks.room,
        marks.ground
    );
    let palace_tally = &figures.palaces;
    if palace_tally.wanted > 0 {
        println!(
            "  palaces that stand: {} of {}; dropped for the room {}, for the ground {}",
            palace_tally.stand, palace_tally.wanted, palace_tally.room, palace_tally.ground
        );
    }
    // the ten largest places, with the houses beside their sides
    let mut rows: Vec<PlaceRow> = (0..places.len()).map(|_| PlaceRow::default()).collect();
    for (at, group) in places.iter().enumerate() {
        if let Some(row) = rows.get_mut(at) {
            row.buildings = group.members.len();
        }
    }
    for (at, one) in figures.places.iter().enumerate() {
        if let Some(row) = rows.get_mut(at) {
            row.wanted = one.wanted;
            row.stand = one.stand;
            row.marks_wanted = one.marks_wanted;
            row.marks_stand = one.marks_stand;
        }
    }
    let mut order: Vec<usize> = (0..places.len()).collect();
    order.sort_by(|&a, &b| {
        let big = |i: usize| rows.get(i).map_or(0, |row| row.buildings);
        big(b).cmp(&big(a)).then_with(|| a.cmp(&b))
    });
    println!(
        "  the ten largest places, with the houses beside their sides and the points of interest:"
    );
    println!("        buildings  at            houses          points of interest");
    println!("                               wanted  stand    wanted  stand");
    for at in order.iter().take(10) {
        let (Some(group), Some(row)) = (places.get(*at), rows.get(*at)) else {
            continue;
        };
        let centre = group
            .members
            .first()
            .and_then(|&i| all_sites.get(i))
            .map_or((f64::NAN, f64::NAN), |site| site.rect.centre);
        println!(
            "  {:>9}  ({:5.0}, {:5.0})  {:6}  {:5}    {:6}  {:5}",
            row.buildings,
            centre.0,
            centre.1,
            row.wanted,
            row.stand,
            row.marks_wanted,
            row.marks_stand
        );
    }
}
