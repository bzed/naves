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
//! `cargo run --release -p naves-export --example building-check judge <project dir> [--pictures <dir>] [--choices <file>] [--place <name or x,y>]...`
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
//! `judge` is the last measurement before the maintainer looks at the towns (design 8, Task 21). It builds the map once
//! without the buildings, plans and places as the stage does, and prints one table: every fault of `check_built` and
//! every pair of placed outlines that share ground (counted here as a second opinion), the findings `building_check`
//! that the build would tell, the share of the farms and of the hamlets that stands, the share of the landmarks that
//! stands, how many towns cover 14 to 17 % of their ground with the outlines of their houses (and the same for the
//! villages, without a goal), how many of the main buildings beside a small street are square to it and how many do
//! not turn their back to it, the seconds of `place`, how many of the buildings near a road in reality stand 5, 10 and
//! 20 m further from every road as built than in reality, and how many short dead ends lead to a building in reality and
//! to none in the game. Then the figures of the houses that fit (design 2027-01-02): models made for one thing that stand
//! for another, the huts of the mountains with a model of their own, the camp houses among other buildings, and the
//! dwellings with the houses of three sets and more around them. A figure that misses is printed with its cause: what was
//! dropped and why, how far the buildings moved, and which part of the rules placed them. With a picture dir it writes
//! pictures from above (SVG, and PNG where a converter is there) of the places named with `--place`, or of the largest
//! ones, and of the best and the worst village: the roads, water, rails and lots as built, the houses filled by the
//! part that placed them with a mark at every entrance, and the buildings that do not stand as outlines — the ones
//! the choice left out in the colour of the reason, the ones it never took light and thin. `--choices` writes a line for
//! every chosen building to a file, with tabs: id, kind of group, number of the group, role, category, length and width,
//! the model the plan chose, the one that stands (empty without one) and the tags. Nothing is written to the project.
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

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use naves_core::buildings::network::StreetClass;
use naves_core::buildings::network::{
    Extent, RoadChanges, RoadRule, Served, apply, at_lots, driveways, exempt, farm_roads,
    grey_roads, service_roads, street_classes,
};
use naves_core::buildings::{
    BuildingId, BuildingModel, BuildingPlan, BuildingReport, BuildingsBuilt, Built, Category,
    DropReason, EarthReport, Fault, FindingsInput, GROUP_M, Ground, Group, GroupKind, HouseSet,
    MOVE_MAX_M, ModelSet, NoHeight, Obstacle, Part, PlaceInput, PlaceKind, Placed, PlacedBuilding,
    PlanInput, Purpose, ReadSites, Role, Seat, Site, Space, Standing, Suits, SuitsInput, UserSites,
    apart_m, best_yaw, built_up_m2, category, centre_at, check, check_built, findings, fits,
    footprint, groups, groups_at, held_ground, name_of, pads_moved, place, plan, provisional,
    purposes, read_sites, roles, shorter, smaller, stand_ins, suits, touching, whole, zero_at,
};
use naves_core::catalog::{Family, LineKind, RoadLook};
use naves_core::checks::PieceCheck;
use naves_core::dem::Dem;
use naves_core::edits::ElementId;
use naves_core::edits::apply::apply_way_edits;
use naves_core::edits::objects::{ObjectAction, ObjectEdits};
use naves_core::edits::ways::WayEdits;
use naves_core::features::{Feature, FeatureKind, road_features, small_streets};
use naves_core::fill::rng::hash_of;
use naves_core::flat::{Point, Rect, dot, hull, overlap_area, push, segment_distance};
use naves_core::heightmap::{Heightmap, MapGeo, build_heightmap};
use naves_core::lot::LotArea;
use naves_core::lot::areas;
use naves_core::netclean::components;
use naves_core::objects::{ObjectId, PlacedObject};
use naves_core::osm::{RawWay, assemble, land_from, ways_from};
use naves_core::osmcopy::project_data;
use naves_core::project::{Project, Scale};
use naves_core::rail::point_along;
use naves_core::roadnet::{RoadGraph, Stretch, build_graph, chains, polyline_length, split_rails};
use naves_core::stop::Stop;
use naves_core::surface::SurfaceClass;
use naves_core::surround::{
    BuiltLine, Followers, KeepKind, LineKind as MapKind, Outline, Surroundings, area_surroundings,
};
use naves_core::validate::{Rule, Violation};
use naves_export::building_catalog::BuildingCatalog;
use naves_export::generate::{
    BuiltSpan, Generated, Stages, StreetPieces, generate_changed, generate_with,
};
use naves_export::tools::Tools;
use naves_formats::osm::OsmData;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: building-check streets <project dir> [dump dir] | colours <project dir> | follow <project dir> [dump dir] | sites <project dir> | models <project dir> | heights <project dir> | place <project dir> | walls <project dir> | groups <project dir> | sides <project dir> | rows <project dir> (the same run as place) | town-heights <project dir> [picture dir] | judge <project dir> [--pictures <dir>] [--choices <file>] [--place <name or x,y>]...";

/// A piece further from its line than this is off it, in metres.
const OFF_LINE_M: f64 = 4.0;
/// A line without a road for longer than this is more than a rounded corner, in metres.
const BARE_M: f64 = 10.0;
/// Up to so many of the worst places are printed for each build; the dump has them all.
const WORST: usize = 15;

/// A camp house with four other buildings this near, in map metres, stands among houses.
const CAMP_ALONE_M: f64 = 100.0;
/// Under this share of the dwellings, in percent, may have houses of three sets and more around them.
const MIXED_PCT: f64 = 10.0;
/// Under this share of the buildings with `building:levels`, in percent, may be more than a storey higher: the game has
/// nothing low enough for them.
const HIGHER_PCT: f64 = 2.0;

/// Keys of tags, by their start, that say nothing of what a building is.
const QUIET_TAGS: [&str; 9] = [
    "addr", "contact", "name", "note", "phone", "ref", "source", "website", "wiki",
];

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
        // the one run there is: `place` and `rows` are the same, and print the figures of both
        return stage(Path::new(&dir));
    }
    if command == "town-heights" {
        return town_heights(Path::new(&dir), args.next().as_deref().map(Path::new));
    }
    if command == "judge" {
        let mut pictures: Option<PathBuf> = None;
        let mut names: Vec<String> = Vec::new();
        let mut choices: Option<PathBuf> = None;
        while let Some(option) = args.next() {
            match option.as_str() {
                "--pictures" => pictures = args.next().map(PathBuf::from),
                "--choices" => choices = args.next().map(PathBuf::from),
                "--place" => names.extend(args.next()),
                other => return Err(format!("{USAGE}\nno option {other}").into()),
            }
        }
        return judge(
            Path::new(&dir),
            pictures.as_deref(),
            choices.as_deref(),
            &names,
        );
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
    /// By [`NoHeight`], the sea with the fixed ground: refused, of those stand moved, of the rest stand with another model.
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
    let set = ModelSet::for_climate(catalog.models(), project.climate);
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let user = UserSites::default();
    let plan = plan_of(&inputs, &project, catalog.models(), &user, cell_m);
    let suits = suits_of(&inputs, &project, &found, &all_roles);
    let choices = choices(
        &plan,
        sites,
        &suits,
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
            NoHeight::Fixed | NoHeight::Sea => &mut tally.fixed,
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
    /// The ground of the terrain data, before anything is built on it.
    terrain: Heightmap,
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
    let dem: Vec<_> = project.sources.dem.iter().map(|p| dir.join(p)).collect();
    Ok(Inputs {
        terrain: build_heightmap(project, &Dem::open(&dem)?)?,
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
        climate: project.climate,
        terrain: Some(&inputs.terrain),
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

/// What suits every building of OpenStreetMap, as the plan sees it.
fn suits_of(inputs: &Inputs, project: &Project, found: &[Group], roles: &[Role]) -> Vec<Suits> {
    let sites = &inputs.read.sites;
    let mut standing: Vec<Standing> = (0..sites.len())
        .map(|i| Standing {
            group: GroupKind::Single,
            role: roles.get(i).copied().unwrap_or(Role::Main),
        })
        .collect();
    for group in found {
        for &i in &group.members {
            if let Some(one) = standing.get_mut(i) {
                one.group = group.kind;
            }
        }
    }
    suits(&SuitsInput {
        sites,
        standing: &standing,
        scale: &project.scale,
        terrain: Some(&inputs.terrain),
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

/// Whether `p` lies in the box `low`..`high`, `low` being its south-west corner and `high` its north-east one.
fn in_the_picture(low: Point, high: Point, p: Point) -> bool {
    p.0 >= low.0 && p.0 <= high.0 && p.1 >= low.1 && p.1 <= high.1
}

/// Whether the segment `a`-`b` comes into the box `low`..`high`: a river may cross a picture with both of its ends
/// outside it.
fn line_comes_in(low: Point, high: Point, a: Point, b: Point) -> bool {
    // the part of the segment that is inside, as a share of its length: the sides of the box narrow it, and where it
    // turns empty nothing of the segment is in there
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let mut from = 0.0_f64;
    let mut to = 1.0_f64;
    for (p, q) in [
        (-dx, a.0 - low.0),
        (dx, high.0 - a.0),
        (-dy, a.1 - low.1),
        (dy, high.1 - a.1),
    ] {
        if p == 0.0 {
            // the segment runs along this side: no part of it is in the box where it starts outside it
            if q < 0.0 {
                return false;
            }
            continue;
        }
        let cross = q / p;
        if p < 0.0 {
            from = from.max(cross);
        } else {
            to = to.min(cross);
        }
        if from > to {
            return false;
        }
    }
    true
}

/// Whether the line of points comes into the box, a strip of water, a rail bed or a path among them.
fn polyline_comes_in(low: Point, high: Point, line: &[Point]) -> bool {
    if let [only] = line {
        return in_the_picture(low, high, *only);
    }
    line.windows(2)
        .any(|pair| matches!(pair, [a, b] if line_comes_in(low, high, *a, *b)))
}

/// Whether a ring comes into the box: a corner of it inside, a wall of it crossing the box, or the ring around the box
/// as a whole, as a lake that holds the whole picture does.
fn ring_comes_in(low: Point, high: Point, ring: &[Point]) -> bool {
    if ring.iter().any(|&p| in_the_picture(low, high, p)) {
        return true;
    }
    polyline_comes_in(low, high, ring)
        || ring_holds(
            ring,
            (f64::midpoint(low.0, high.0), f64::midpoint(low.1, high.1)),
        )
}

/// The two steps of the stage on the whole map, as the build will call them: `plan` and `place`, with the ground, the
/// models and the lots as built, and the figures of both.
#[expect(
    clippy::too_many_lines,
    reason = "a developer tool: the plan, the placing and every figure of both in one place"
)]
fn stage(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let inputs = inputs(dir, &project, &data, &frame)?;
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let stages = Stages {
        small_streets: true,
        water: true,
        keep_surroundings: true,
        ..Stages::NO_PLANTS
    };
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let models = catalog.models();
    // no building of this map is edited: the figures are those of the rules alone
    let user = UserSites::default();
    let started = Instant::now();
    let plan = plan_of(&inputs, &project, models, &user, cell_m);
    let plan_s = started.elapsed().as_secs_f64();
    // the roads as this plan leaves them: a map with every road would hold the houses off streets that are not there
    eprintln!("building the map with the roads of the plan");
    let started = Instant::now();
    let out = generate_changed(dir, &project, &tools, stages, &plan.changes, &|_| {})?;
    println!("map built in {:.0} s", started.elapsed().as_secs_f64());
    let around = out.surroundings.as_ref().ok_or("no surroundings")?;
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
    let after = apply(&inputs.graph, &plan.changes);
    let followers = Followers::new(around);
    let started = Instant::now();
    let built = place(&PlaceInput {
        climate: project.climate,
        plan: &plan,
        sites: &inputs.read,
        models,
        around,
        graph: &after,
        followers: &followers,
        scale: &project.scale,
        base: &out.heightmap,
        fixed: &fixed,
        map_m: project.map_size_m(),
        stop: &Stop::NEVER,
    })?;
    let place_s = started.elapsed().as_secs_f64();
    let took = built.took_s;
    println!(
        "time: plan {plan_s:.3} s, place {place_s:.3} s: the user's {:.3}, the points of interest {:.3}, the singles and farms {:.3}, the sides {:.3}, the yards {:.3}, the outbuildings {:.3}, the last resort {:.3}",
        took.user,
        took.marks,
        took.farms,
        took.sides,
        took.yards,
        took.outbuildings,
        took.last_resort
    );
    println!(
        "  {} of the buildings that stand were saved by the last resort",
        built.saved
    );
    print_by_part(&plan, &inputs.read.sites, &built);
    println!(
        "  doors blocked by another building: {}",
        doors_blocked(&built)
    );
    println!(
        "sites: {} read, {} chosen, {} standing of the {} sites of the map",
        inputs.read.sites.len(),
        plan.chosen.iter().filter(|one| one.is_some()).count(),
        built
            .buildings
            .iter()
            .map(|one| one.id)
            .collect::<BTreeSet<_>>()
            .len(),
        inputs.read.sites.len()
    );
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

/// What the buildings of the villages and towns became of, by the part each plays (design 6.7, rules 1, 2 and 4): the
/// points of interest, the main buildings beside a street, those of a yard, and the outbuildings; the palaces; and the
/// ten largest places.
fn print_by_part(plan: &BuildingPlan<'_>, sites: &[Site], built: &BuildingsBuilt) {
    let standing: BTreeSet<BuildingId> = built.buildings.iter().map(|b| b.id).collect();
    let mut chosen: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut stand: BTreeMap<&'static str, usize> = BTreeMap::new();
    let in_a_place = plan
        .groups
        .iter()
        .filter(|group| matches!(group.kind, GroupKind::Village | GroupKind::Town))
        .flat_map(|group| group.members.iter().copied());
    for i in in_a_place {
        let Some(Some(one)) = plan.chosen.get(i) else {
            continue;
        };
        let part = match one.role {
            Role::Landmark => "point of interest",
            Role::Outbuilding => "outbuilding",
            Role::Main => {
                if plan.feet.get(i).is_some_and(Option::is_some) {
                    "main beside a street"
                } else {
                    "main in the yard"
                }
            }
        };
        *chosen.entry(part).or_default() += 1;
        if sites.get(i).is_some_and(|site| standing.contains(&site.id)) {
            *stand.entry(part).or_default() += 1;
        }
    }
    println!("villages and towns by the part they play: chosen {chosen:?}");
    println!("                        standing {stand:?}");
    let palaces = (0..sites.len())
        .filter(|&i| plan.categories.get(i).copied().flatten() == Some(Category::Palace))
        .collect::<Vec<usize>>();
    println!(
        "palaces: {} chosen, {} standing",
        palaces.len(),
        palaces
            .iter()
            .filter(|&&i| sites.get(i).is_some_and(|site| standing.contains(&site.id)))
            .count()
    );
    let mut largest: Vec<(usize, usize, usize, Point)> = plan
        .groups
        .iter()
        .map(|group| {
            let mut sum = (0.0, 0.0);
            let mut count = 0.0;
            for &i in &group.members {
                if let Some(site) = sites.get(i) {
                    sum = (sum.0 + site.rect.centre.0, sum.1 + site.rect.centre.1);
                    count += 1.0;
                }
            }
            let middle = if count > 0.0 {
                (sum.0 / count, sum.1 / count)
            } else {
                (0.0, 0.0)
            };
            let chose = group
                .members
                .iter()
                .filter(|&&i| plan.chosen.get(i).is_some_and(Option::is_some))
                .count();
            let now = group
                .members
                .iter()
                .filter_map(|&i| sites.get(i))
                .filter(|site| standing.contains(&site.id))
                .count();
            (group.members.len(), chose, now, middle)
        })
        .collect();
    largest.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.3.0.total_cmp(&b.3.0)));
    println!("the ten largest places: buildings, chosen, standing, at");
    for (buildings, chose, now, at) in largest.iter().take(10) {
        println!(
            "  {buildings:>6}  {chose:>5}  {now:>5}  ({:7.0}, {:7.0})",
            at.0, at.1
        );
    }
}

/// The rectangles of the buildings that stand, from their outlines.
fn rects_of(built: &BuildingsBuilt) -> Vec<(BuildingId, Rect)> {
    built
        .buildings
        .iter()
        .filter_map(|building| {
            let (first, second, fourth) = (
                building.outline.first()?,
                building.outline.get(1)?,
                building.outline.get(3)?,
            );
            let along = (second.0 - first.0, second.1 - first.1);
            let across = (fourth.0 - first.0, fourth.1 - first.1);
            let length = along.0.hypot(along.1);
            if length <= 0.0 {
                return None;
            }
            Some((
                building.id,
                Rect {
                    centre: (
                        first.0 + along.0.midpoint(across.0),
                        first.1 + along.1.midpoint(across.1),
                    ),
                    along: (along.0 / length, along.1 / length),
                    half: (length / 2.0, across.0.hypot(across.1) / 2.0),
                },
            ))
        })
        .collect()
}

/// How many places before a door of a building another building stands on (design 6.8, the fault of the check).
fn doors_blocked(built: &BuildingsBuilt) -> usize {
    let rects = rects_of(built);
    let mut blocked = 0;
    for building in &built.buildings {
        for front in &building.fronts {
            let taken = rects
                .iter()
                .any(|(id, other)| *id != building.id && push(front, other, 0.0).is_some());
            blocked += usize::from(taken);
        }
    }
    blocked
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
    suits: &[Suits],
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
    let anything = Suits::default();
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
            let suits = suits.get(i).unwrap_or(&anything);
            Choice {
                wanted: Some(chosen.category),
                standing,
                first: provisional(site, chosen.category, standing, suits, set, seed),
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
    let set = ModelSet::for_climate(catalog.models(), project.climate);
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let user = UserSites::default();
    let plan = plan_of(&inputs, &project, catalog.models(), &user, cell_m);
    let suits = suits_of(&inputs, &project, &found, &all_roles);
    let choices = choices(
        &plan,
        sites,
        &suits,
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
    let as_planned: Vec<Stands<'_>> = (sites.iter().zip(&choices))
        .filter_map(|(site, choice)| {
            Some(Stands {
                site,
                model: choice.model?,
                at: site.rect.centre,
            })
        })
        .collect();
    println!("as the plan has them, before they are placed:");
    print_figures(&look_of(&as_planned));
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
/// The real metres from the wall of `room` to the edge of a small street whose centre line runs `at` map metres from
/// the map's origin and whose half width is `half_m` map metres. The house is at its real place, so the half width of
/// the street is scaled to reality as well.
fn wall_to_street_edge(room: &Rect, at: Point, half_m: f64, horizontal: f64) -> f64 {
    away_from(room, (at.0 / horizontal, at.1 / horizontal)) - half_m / horizontal
}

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

/// The figures of [`plan`] on the project: what every kind of group reads and what of it is chosen and why the rest is
/// not, the landmarks of the villages and towns, the share of the built-up ground the chosen cover, what the rules change
/// on the roads, and how many buildings the handing out of 6.4 chose back and how many sites 6.5 gave another model.
fn sides(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    let inputs = inputs(dir, &project, &data, &frame)?;
    let tools = Tools::locate()?;
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    // no building of this project is edited by hand: the figures are those of the rules alone
    let user = UserSites::default();
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let started = Instant::now();
    let plan = plan_of(&inputs, &project, catalog.models(), &user, cell_m);
    let plan_s = started.elapsed().as_secs_f64();
    println!(
        "sites: {}; groups: {}; the plan of all of it in {plan_s:.3} s",
        inputs.read.sites.len(),
        plan.groups.len()
    );
    print_plan(&plan, &inputs, project.buildings.density);
    Ok(())
}

/// What [`plan`] made of one project, for [`sides`]: the buildings that are read, chosen and left out by kind of group
/// and by reason, the landmarks of the villages and towns, the share of the built-up ground the chosen cover, the roads
/// the rules change, and what the handing out and [`vary`] did.
#[expect(
    clippy::too_many_lines,
    reason = "a developer tool: every figure of one plan in one place"
)]
fn print_plan(plan: &BuildingPlan<'_>, inputs: &Inputs, density: f64) {
    let sites = &inputs.read.sites;
    let mut kind_of: Vec<Option<GroupKind>> = vec![None; sites.len()];
    for group in &plan.groups {
        for &i in &group.members {
            if let Some(slot) = kind_of.get_mut(i) {
                *slot = Some(group.kind);
            }
        }
    }
    let index: BTreeMap<BuildingId, usize> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| (site.id, i))
        .collect();
    let kind_of_id = |id: &BuildingId| {
        index
            .get(id)
            .and_then(|&i| kind_of.get(i))
            .copied()
            .flatten()
    };
    let in_a_place = |i: usize| {
        matches!(
            kind_of.get(i).copied().flatten(),
            Some(GroupKind::Village | GroupKind::Town)
        )
    };
    println!("\nat a density of {density:.3}, by kind of group:");
    for kind in [
        GroupKind::Single,
        GroupKind::Farm,
        GroupKind::Village,
        GroupKind::Town,
    ] {
        let read = kind_of.iter().filter(|one| **one == Some(kind)).count();
        let chosen = plan
            .chosen
            .iter()
            .enumerate()
            .filter(|(i, slot)| slot.is_some() && kind_of.get(*i).copied().flatten() == Some(kind))
            .count();
        let mut why: Vec<String> = Vec::new();
        for reason in DropReason::ALL {
            let many = plan
                .dropped
                .iter()
                .filter(|(id, own)| *own == reason && kind_of_id(id) == Some(kind))
                .count();
            if many > 0 {
                why.push(format!("{} {many}", reason.id()));
            }
        }
        println!(
            "  {kind:?}: {read} read, {chosen} chosen{}",
            if why.is_empty() {
                String::new()
            } else {
                format!("; left out: {}", why.join(", "))
            }
        );
    }
    let marks_read = plan
        .roles
        .iter()
        .enumerate()
        .filter(|(i, role)| **role == Role::Landmark && in_a_place(*i))
        .count();
    let marks_chosen = plan
        .chosen
        .iter()
        .enumerate()
        .filter(|(i, slot)| {
            slot.as_ref().is_some_and(|one| one.role == Role::Landmark) && in_a_place(*i)
        })
        .count();
    println!("  landmarks of the villages and towns: {marks_read} read, {marks_chosen} chosen");
    // what the outlines of the chosen cover of the built-up ground of their group
    let covered = |group: &Group| -> f64 {
        group
            .members
            .iter()
            .filter_map(|&i| plan.chosen.get(i).and_then(Option::as_ref))
            .filter_map(|one| one.built.as_ref())
            .filter_map(Built::shape)
            .map(|shape| 4.0 * shape.rect.half.0 * shape.rect.half.1)
            .sum()
    };
    let mut villages: Vec<(usize, f64)> = Vec::new();
    let mut towns: Vec<(usize, f64)> = Vec::new();
    for group in &plan.groups {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let ground = built_up_m2(sites, &group.members, &|_| false);
        let percent = share(covered(group), ground);
        let into = if group.kind == GroupKind::Town {
            &mut towns
        } else {
            &mut villages
        };
        into.push((group.members.len(), percent));
    }
    for (kind, of) in [("village", &villages), ("town", &towns)] {
        if of.is_empty() {
            continue;
        }
        let mut shares: Vec<f64> = of.iter().map(|(_, percent)| *percent).collect();
        shares.sort_by(f64::total_cmp);
        println!(
            "  {kind}s: {} groups, {:.1} % of the built-up ground covered at the median, {:.1} % at the 90th, {:.1} % at the most",
            of.len(),
            median(&shares),
            nearest_rank(&shares, 90),
            shares.last().copied().unwrap_or_default()
        );
    }
    if let Some((members, percent)) = towns.iter().max_by_key(|(members, _)| *members) {
        println!("  the largest town: {members} buildings, {percent:.1} % of its ground covered");
    }
    // what the rules of the roads change, in stretches and in metres of the map
    let mut gravel: BTreeMap<&'static str, (usize, f64)> = BTreeMap::new();
    let mut gone: BTreeMap<&'static str, (usize, f64)> = BTreeMap::new();
    for (id, change) in &plan.changes.stretches {
        let length = inputs
            .graph
            .stretches
            .iter()
            .find(|stretch| &stretch.id == id)
            .map_or(0.0, |stretch| polyline_length(&stretch.points));
        if let Some(rule) = change.gravel {
            let entry = gravel.entry(rule.id()).or_default();
            entry.0 += 1;
            entry.1 += length;
        }
        if let Some((rule, extent)) = &change.extent {
            let metres = changed_m(length, extent);
            let entry = gone.entry(rule.id()).or_default();
            entry.0 += 1;
            entry.1 += metres;
        }
    }
    let words = |of: &BTreeMap<&'static str, (usize, f64)>| -> String {
        if of.is_empty() {
            return "none".to_string();
        }
        let mut parts: Vec<String> = Vec::new();
        for (rule, (many, metres)) in of {
            parts.push(format!("{rule} {many} ({metres:.0} m)"));
        }
        parts.join(", ")
    };
    println!(
        "  roads changed by the rules: gravel {}; removed or cut {}; {} driveways cut or gone",
        words(&gravel),
        words(&gone),
        plan.changes.driveways.len()
    );
    println!(
        "  the handing out of 6.4 brought {} buildings back after the roads had changed; {} sites got another model (6.5)",
        plan.raised, plan.varied
    );
}

/// The middle of the values of `sorted`.
/// The metres of a stretch of `length` that a rule takes away: all of it where it goes, and where it is cut the part
/// that does not stay. [`Extent::Cut`] names the part of the stretch that is left.
fn changed_m(length: f64, extent: &Extent) -> f64 {
    match extent {
        Extent::Remove => length,
        Extent::Cut { from_m, to_m } => (length - (to_m - from_m)).max(0.0),
    }
}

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

/// A share as a percentage, 0 for no ground at all.
fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        100.0 * part / whole
    } else {
        0.0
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
    let parting = parting(&pairs, below);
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

/// The pairs that part at a grouping distance of `below`: a pair stays together up to the distance [`apart_m`] names and
/// parts below it, so its own distance is more than `below`.
fn parting<'a, T: Copy>(
    pairs: &[(f64, &'a Group, T, T)],
    below: f64,
) -> Vec<(f64, &'a Group, T, T)> {
    pairs
        .iter()
        .filter(|(was, _, _, _)| *was > below)
        .copied()
        .collect()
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
    let set = ModelSet::for_climate(models, project.climate);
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
    let suits = suits_of(&inputs, &project, &found, &all_roles);
    let anything = Suits::default();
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
            let wall_to_edge = wall_to_street_edge(&room, foot.at, street.half_m, horizontal);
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
        let suits = suits.get(i).unwrap_or(&anything);
        let Some(model) = provisional(site, category_of, standing, suits, &set, seed) else {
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
        match (
            has(NoHeight::Fixed) || has(NoHeight::Sea),
            has(NoHeight::TooMuchEarth),
        ) {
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
                Some(NoHeight::Sea) => "sea",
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
    convert(&file, PICTURE_PX);
    Ok(())
}

/// The PNG of `svg` beside it, with whichever converter is on the machine: `wide` pixels across, which is
/// [`PICTURE_PX`] for the pictures of a place and more for one that has a legend beside it.
fn convert(svg: &Path, wide: u32) {
    let png = svg.with_extension("png");
    let width = wide.to_string();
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

// ---- the judge: the last measurement before the maintainer looks at the towns (design 8) ----

/// The most two placed outlines may share, in square map metres, for the figure that no two of them overlap: the same
/// tolerance the check of the placed buildings uses, so that row houses that touch share nothing.
const SHARED_M2: f64 = 0.01;

/// How far a main building may be from a small street and still count for the figures of design 8, in map metres from
/// its walls to the centre line of the street.
const BESIDE_STREET_M: f64 = 25.0;

/// How far a wall may be off square to its street and still count as square, in degrees.
const SQUARE_DEG: f64 = 10.0;

/// The share of the built-up ground of a town that the outlines of its buildings cover on the official maps, in
/// percent (design 6.4, rule 1, measured in the study of section 2).
const COVERED_PCT: (f64, f64) = (14.0, 17.0);

/// What design 8 wants of the figures, in percent: the buildings of the farms and of the hamlets that stand, the
/// landmarks that stand, the houses beside a street that are square to it and that do not turn their back to it.
const FARM_KEPT_PCT: f64 = 80.0;
/// The landmarks of design 8 that must stand.
const LANDMARK_KEPT_PCT: f64 = 65.0;
/// The houses beside a small street that must be square to it.
const SQUARE_PCT: f64 = 80.0;
/// And the ones that must not turn their back to it.
const FACING_PCT: f64 = 90.0;

/// The time `place` may take, in seconds (design 7; Task 21a).
const PLACE_S: f64 = 20.0;

/// The side of a picture of a town, in map metres, its width in pixels, and half the length of the mark at an
/// entrance.
const TOWN_M: f64 = 500.0;
const TOWN_PX: u32 = 1600;

/// The width of the band right of the map where the legend stands: the legend is drawn outside the map, as Task 21e
/// asks, so that it hides no house.
const LEGEND_PX: u32 = 470;

const TICK_M: f64 = 1.8;

/// A place has too many streets from this many times the metres per hectare it has in reality (design 6.6, rule 6).
const STREETS_TIMES: f64 = 1.25;

/// A building lies over a road from this many metres on: the room the placing may leave itself (design 6.10).
const OVER_ROAD_M: f64 = 0.3;

/// A village is worth a picture from, so many buildings did the choice keep of it.
const VILLAGE_MOST: usize = 14;

/// The colours of the pictures: Okabe and Ito's palette, which a colour-blind reader can tell apart, and the greys of
/// the roads.
const MARK_COLOUR: &str = "#d55e00";
const MAIN_HOUSE_COLOUR: &str = "#0072b2";
const YARD_HOUSE_COLOUR: &str = "#56b4e9";
const OUTBUILDING_COLOUR: &str = "#009e73";
const NO_ROOM_LINE: &str = "#cc79a7";
const NO_HEIGHT_LINE: &str = "#e69f00";
const NO_MODEL_LINE: &str = "#000000";
const DENSITY_LINE: &str = "#d0d0d0";
const MAIN_ROAD: &str = "#4d4d4d";
const SMALL_ROAD: &str = "#8c8c8c";
const PATH_ROAD: &str = "#bdbdbd";
const RAIL_LINE: &str = "#333333";
const WATER_FILL: &str = "#c6dbef";
const LOT_FILL: &str = "#f0e442";

/// What one figure of [`judge`] came to: what it is, what came out, what design 8 wants of it, and whether it is met.
struct Figure {
    /// What it is.
    name: String,
    /// What came out, as it is printed.
    value: String,
    /// What is wanted, as it is printed; empty where nothing is.
    goal: String,
    /// Whether it is met; `None` where it has no goal.
    met: Option<bool>,
}

impl Figure {
    /// A figure that is printed and not judged.
    fn plain(name: impl Into<String>, value: impl Into<String>) -> Figure {
        Figure {
            name: name.into(),
            value: value.into(),
            goal: String::new(),
            met: None,
        }
    }

    /// A figure that must be none of something.
    fn none_of(name: impl Into<String>, count: usize) -> Figure {
        Figure {
            name: name.into(),
            value: format!("{count}"),
            goal: "0".to_string(),
            met: Some(count == 0),
        }
    }

    /// A share that must be at least `goal` percent.
    fn at_least(name: impl Into<String>, part: usize, all: usize, goal: f64) -> Figure {
        let percent = share_of(part, all);
        Figure {
            name: name.into(),
            value: format!("{part} of {all} = {percent:.0} %"),
            goal: format!("at least {goal:.0} %"),
            met: Some(all > 0 && percent >= goal),
        }
    }

    /// A share that must be under `goal` percent.
    fn at_most(name: impl Into<String>, part: usize, all: usize, goal: f64) -> Figure {
        let percent = share_of(part, all);
        Figure {
            name: name.into(),
            value: format!("{part} of {all} = {percent:.0} %"),
            goal: format!("under {goal:.0} %"),
            met: Some(percent < goal),
        }
    }

    /// A figure that must be at most `goal` seconds.
    fn at_most_s(name: impl Into<String>, seconds: f64, goal: f64) -> Figure {
        Figure {
            name: name.into(),
            value: format!("{seconds:.1} s"),
            goal: format!("at most {goal:.0} s"),
            met: Some(seconds <= goal),
        }
    }
}

/// A figure of [`judge`] and, where it misses, what it is about: the kinds of group whose misses are told.
struct Judged {
    /// The figure itself.
    figure: Figure,
    /// The kinds of group the figure counts, for the split of a miss; empty for a figure that is about no group.
    about: &'static [GroupKind],
}

/// The table of [`judge`]: what it is, what came out, what design 8 wants, and whether it is met.
fn print_figures(judged: &[Judged]) {
    println!("\n{:<62} {:>24} {:>14}  says", "figure", "value", "goal");
    for one in judged {
        let figure = &one.figure;
        println!(
            "{:<62} {:>24} {:>14}  {}",
            figure.name,
            figure.value,
            figure.goal,
            match figure.met {
                Some(true) => "ok",
                Some(false) => "MISSES",
                None => "-",
            }
        );
    }
}

/// Which part of design 6.7 placed a building: a point of interest, a house beside a street, a house in a yard, or an
/// outbuilding.
fn part_of(plan: &BuildingPlan<'_>, site: usize) -> &'static str {
    // a house of the reserve stands at the side of its street as well
    let beside = plan.feet.get(site).is_some_and(Option::is_some)
        || plan.reserve.iter().any(|one| one.site == site);
    match plan.roles.get(site) {
        Some(Role::Landmark) => "point of interest",
        Some(Role::Outbuilding) => "outbuilding",
        Some(Role::Main) if beside => "main beside a street",
        _ => "main in a yard",
    }
}

/// What a figure that misses is made of (design 8: a figure that misses is reported with its cause, not repaired and
/// not measured in a kinder way): what of the groups it counts was dropped and why, how far the buildings that stand
/// moved, and which part of the rules placed them. How many the last resort saved is the whole map's: the placing
/// counts them and keeps no record of which they are.
fn print_cause(
    title: &str,
    kinds: &[GroupKind],
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    built: &BuildingsBuilt,
    kind_of: &[Option<GroupKind>],
    index: &BTreeMap<BuildingId, usize>,
) {
    let of_a_kind = |i: usize| {
        kind_of
            .get(i)
            .copied()
            .flatten()
            .is_some_and(|kind| kinds.contains(&kind))
    };
    let standing: BTreeSet<BuildingId> = built.buildings.iter().map(|b| b.id).collect();
    let mut dropped: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (id, reason) in &built.dropped {
        if index.get(id).copied().is_some_and(of_a_kind) {
            *dropped.entry(reason.id()).or_default() += 1;
        }
    }
    let mut moved: Vec<f64> = built
        .buildings
        .iter()
        .filter(|building| index.get(&building.id).copied().is_some_and(of_a_kind))
        .map(|building| building.moved_m)
        .collect();
    moved.sort_by(f64::total_cmp);
    let mut parts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (i, site) in sites.iter().enumerate() {
        if standing.contains(&site.id) && of_a_kind(i) {
            *parts.entry(part_of(plan, i)).or_default() += 1;
        }
    }
    println!("  why `{title}` misses:");
    println!("    dropped by reason: {dropped:?}");
    println!(
        "    the buildings of those groups that stand moved median {:.1}, 90 % {:.1}, max {:.1} m",
        median(&moved),
        percent_of(&moved, 90),
        percent_of(&moved, 100)
    );
    println!(
        "    standing by the part that placed them: {parts:?}; {} of the whole map by the last resort",
        built.saved
    );
}

/// The pairs of rectangles of two placed buildings that share ground, with how much they share: counted here and not
/// by [`check_built`], as a second opinion on the check and as the figure of design 8.
fn overlaps(built: &BuildingsBuilt) -> Vec<(BuildingId, BuildingId, f64)> {
    let rects = rects_of(built);
    let mut found = Vec::new();
    for (at, (id, rect)) in rects.iter().enumerate() {
        let reach = rect.half.0.hypot(rect.half.1);
        for (other, other_rect) in rects.iter().skip(at.saturating_add(1)) {
            let apart =
                (other_rect.centre.0 - rect.centre.0).hypot(other_rect.centre.1 - rect.centre.1);
            if apart > reach + other_rect.half.0.hypot(other_rect.half.1) {
                continue;
            }
            let shared = overlap_area(rect, other_rect);
            if shared > SHARED_M2 {
                found.push((*id, *other, shared));
            }
        }
    }
    found
}

/// The angle between two directions in degrees, 0 to 180; 90 where one of them has none.
fn angle_between(a: Point, b: Point) -> f64 {
    let (one, other) = (a.0.hypot(a.1), b.0.hypot(b.1));
    if one <= 0.0 || other <= 0.0 || !one.is_finite() || !other.is_finite() {
        return 90.0;
    }
    (((a.0 * b.0 + a.1 * b.1) / (one * other)).clamp(-1.0, 1.0))
        .acos()
        .to_degrees()
}

/// Whether a wall of `rect` is square to a street that runs in the direction `along`, within `degrees`: the walls are
/// the two axes of the rectangle, a quarter turn apart, so a wall across the street is the same building as one along
/// it and the two readings of "square" are one test.
fn square_to(rect: &Rect, along: Point, degrees: f64) -> bool {
    if unit(along).is_none() || unit(rect.along).is_none() {
        return false;
    }
    let off = angle_between(rect.along, along);
    let off = off.min((180.0 - off).abs());
    off <= degrees || off >= 90.0 - degrees
}

/// Which wall of a building a direction belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wall {
    /// The wall that faces the street.
    Towards,
    /// The wall opposite it.
    Opposite,
    /// One of the two between.
    Side,
}

/// The unit direction of `v`, or `None` where it has none.
fn unit(v: Point) -> Option<Point> {
    let length = v.0.hypot(v.1);
    if length > 0.0 && length.is_finite() {
        Some((v.0 / length, v.1 / length))
    } else {
        None
    }
}

/// Which of the four walls of `rect` a direction comes out of: the wall whose own unit direction is nearest to it.
/// The walls are `+along`, `-along`, `+across` and `-across`, and the opposite of the n-th is its neighbour in that
/// pair, `n ^ 1`.
fn nearest_wall(rect: &Rect, out: Point) -> usize {
    let (east, north) = unit(rect.along).unwrap_or((1.0, 0.0));
    let side = (-north, east);
    let walls = [(east, north), (-east, -north), side, (-side.0, -side.1)];
    walls
        .iter()
        .enumerate()
        .max_by(|a, b| dot(*a.1, out).total_cmp(&dot(*b.1, out)))
        .map_or(0, |(number, _)| number)
}

/// Which wall of `rect` the direction `out` belongs to, of the walls told by the direction `towards` the street.
fn wall_of(rect: &Rect, towards: Point, out: Point) -> Wall {
    let (Some(towards), Some(out)) = (unit(towards), unit(out)) else {
        return Wall::Side;
    };
    let facing = nearest_wall(rect, towards);
    let mine = nearest_wall(rect, out);
    if mine == facing {
        Wall::Towards
    } else if mine == facing ^ 1 {
        Wall::Opposite
    } else {
        Wall::Side
    }
}

/// How far the segment `a`-`b` is from the rectangle `rect`, in map metres, 0 where it cuts it.
fn away_from_segment(rect: &Rect, a: Point, b: Point) -> f64 {
    if cuts(rect, a, b) {
        return 0.0;
    }
    let mut least = away_from(rect, a).min(away_from(rect, b));
    for corner in rect.corners() {
        least = least.min(segment_distance(corner, a, b));
    }
    least
}

/// Whether the segment `a`-`b` cuts the rectangle `rect`: the segment clipped by the four sides of the rectangle in
/// its own frame, after Liang and Barsky.
fn cuts(rect: &Rect, a: Point, b: Point) -> bool {
    let (east, north) = unit(rect.along).unwrap_or((1.0, 0.0));
    let frame = |p: Point| {
        let (dx, dy) = (p.0 - rect.centre.0, p.1 - rect.centre.1);
        (dot((dx, dy), (east, north)), dot((dx, dy), (-north, east)))
    };
    let (from, to) = (frame(a), frame(b));
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (start, end, half) in [
        (from.0, to.0, rect.half.0.max(0.0)),
        (from.1, to.1, rect.half.1.max(0.0)),
    ] {
        let way = end - start;
        if way.abs() < 1e-12 {
            if start.abs() > half {
                return false;
            }
            continue;
        }
        let (one, other) = ((-half - start) / way, (half - start) / way);
        low = low.max(one.min(other));
        high = high.min(one.max(other));
        if low > high {
            return false;
        }
    }
    high >= low
}

/// Where a rectangle is nearest to a street.
struct Near {
    /// How far the walls of the rectangle are from the nearest point of the centre line, in map metres.
    away_m: f64,
    /// The unit direction of the centre line there.
    along: Point,
    /// The nearest point of the centre line, in map metres.
    at: Point,
}

/// The nearest point of the streets `runs` to `rect`, and the direction of the line there; `None` for no run.
fn street_near(rect: &Rect, runs: &[&[Point]]) -> Option<Near> {
    let mut best: Option<Near> = None;
    for run in runs {
        for pair in run.windows(2) {
            let [a, b] = *pair else { continue };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if length <= 0.0 {
                continue;
            }
            let along = ((b.0 - a.0) / length, (b.1 - a.1) / length);
            let away = away_from_segment(rect, a, b);
            if !away.is_finite() || best.as_ref().is_some_and(|was| away >= was.away_m) {
                continue;
            }
            best = Some(Near {
                away_m: away,
                along,
                at: nearest_on_segment(rect.centre, a, b).0,
            });
        }
    }
    best
}

/// Whether a building turns its back to what lies in the direction `towards` (design 8): none of its entrances is in
/// the wall that faces it or in a side wall, and one is in the wall opposite. `fronts` are the grounds kept free in
/// front of its entrances, whose `along` is the direction out of the wall its entrance is in; a building whose model
/// has no entrance on the ground floor turns its back to nothing.
fn back_to(fronts: &[Rect], rect: &Rect, towards: Point) -> bool {
    let mut opposite = false;
    let mut any_other = false;
    for front in fronts {
        match wall_of(rect, towards, front.along) {
            Wall::Opposite => opposite = true,
            Wall::Towards | Wall::Side => any_other = true,
        }
    }
    opposite && !any_other
}

/// The place on the map that `words` name as `x,y`, in map metres.
fn position_of(words: &str) -> Option<Point> {
    let (x, y) = words.split_once(',')?;
    let (x, y): (f64, f64) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// Whether two names of a place are the same as far as a reader is concerned: the same letters, `ä`, `ö`, `ü` and `ß`
/// also as `ae`, `oe`, `ue` and `ss`, without case, spaces, hyphens, apostrophes and full stops.
fn same_name(one: &str, other: &str) -> bool {
    fn folded(words: &str) -> String {
        let mut out = String::with_capacity(words.len());
        for letter in words.chars().flat_map(char::to_lowercase) {
            match letter {
                'ä' => out.push_str("ae"),
                'ö' => out.push_str("oe"),
                'ü' => out.push_str("ue"),
                'ß' => out.push_str("ss"),
                ' ' | '-' | '\'' | '.' => {}
                other => out.push(other),
            }
        }
        out
    }
    folded(one) == folded(other)
}

/// The five-metre band a distance falls in, for the count of the houses beside a street: 0 to 5 m is 0, 5 to 10 m is
/// 1, and so on.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a distance on a map of some thousand metres, far inside a usize"
)]
fn band_of(metres: f64) -> usize {
    if metres.is_finite() && metres > 0.0 {
        (metres / 5.0) as usize
    } else {
        0
    }
}

/// What one village or one town came to: its name, its group, and the figures of design 6.4 and 8.
struct Settled {
    /// The name of the place inside it, or its middle on the map, `x,y`, where none lies in it.
    name: String,
    /// Its group in [`BuildingPlan::groups`].
    group: usize,
    /// The buildings it was read with, the ones the plan chose, and the ones that stand.
    read: usize,
    chosen: usize,
    standing: usize,
    /// The share of its built-up ground that the outlines of its chosen cover, in percent.
    planned_pct: f64,
    /// And the same for the outlines of the ones that stand.
    standing_pct: f64,
}

/// What every village and every town came to (design 6.4, rule 1, with what stands), in the order of the groups.
///
/// The built-up ground is measured with `&|_| false` for the water, as the plan measures it for the budget: a figure
/// put against the budget must be about the same ground the budget is about.
fn settled(
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    built: &BuildingsBuilt,
    project: &Project,
    places: &[Place],
) -> Vec<Settled> {
    let standing: BTreeSet<BuildingId> = built.buildings.iter().map(|b| b.id).collect();
    let mut planned_m2: BTreeMap<BuildingId, f64> = BTreeMap::new();
    for (i, one) in plan.chosen.iter().enumerate() {
        let (Some(one), Some(site)) = (one, sites.get(i)) else {
            continue;
        };
        let Some(shape) = one.built.as_ref().and_then(Built::shape) else {
            continue;
        };
        planned_m2.insert(site.id, 4.0 * shape.rect.half.0 * shape.rect.half.1);
    }
    let mut standing_m2: BTreeMap<BuildingId, f64> = BTreeMap::new();
    for (id, rect) in rects_of(built) {
        *standing_m2.entry(id).or_default() += 4.0 * rect.half.0.max(0.0) * rect.half.1.max(0.0);
    }
    let mut out = Vec::new();
    for (number, group) in plan.groups.iter().enumerate() {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let ground = built_up_m2(sites, &group.members, &|_| false);
        let members: Vec<&Site> = group.members.iter().filter_map(|&i| sites.get(i)).collect();
        let planned: f64 = members
            .iter()
            .filter_map(|site| planned_m2.get(&site.id).copied())
            .sum();
        let stands: f64 = members
            .iter()
            .filter_map(|site| standing_m2.get(&site.id).copied())
            .sum();
        let (named, _) = group_places(sites, group, &project.scale, places);
        out.push(Settled {
            name: named.first().map_or_else(
                || {
                    let at = middle_of(sites, group);
                    format!("{:.0},{:.0}", at.0, at.1)
                },
                |place| place.name.clone(),
            ),
            group: number,
            read: group.members.len(),
            chosen: group
                .members
                .iter()
                .filter(|&&i| plan.chosen.get(i).is_some_and(Option::is_some))
                .count(),
            standing: members
                .iter()
                .filter(|site| standing.contains(&site.id))
                .count(),
            planned_pct: share(planned, ground),
            standing_pct: share(stands, ground),
        });
    }
    out
}

/// The buildings of one kind of group or of several, and how many of them stand.
fn kept_of(
    kinds: &[GroupKind],
    sites: &[Site],
    kind_of: &[Option<GroupKind>],
    standing: &BTreeSet<BuildingId>,
) -> (usize, usize) {
    let mut now = 0;
    let mut all = 0;
    for (i, site) in sites.iter().enumerate() {
        if !kind_of
            .get(i)
            .copied()
            .flatten()
            .is_some_and(|kind| kinds.contains(&kind))
        {
            continue;
        }
        all += 1;
        now += usize::from(standing.contains(&site.id));
    }
    (now, all)
}

/// The streets and the paths of a place per hectare of the built-up ground it covers: as the map has them, as the rules
/// of design 6.6 leave them, and as reality has them (real metres of the real network per real hectare).
#[derive(Debug, Clone, PartialEq)]
struct Dense {
    name: String,
    kind: GroupKind,
    /// The built-up ground of the place, in map hectares.
    ha: f64,
    /// Metres of street per hectare of built-up ground: now, after the rules, in reality.
    street: [f64; 3],
    /// The same for the paths.
    path: [f64; 3],
}

/// A side of a cell of [`Homes`], in the metres the question is asked in: the reach a road serves a building at.
const HOMES_CELL_M: f64 = 40.0;

/// The cell of a place, [`HOMES_CELL_M`] a side.
fn homes_cell(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a cell of a map of at most 1e9 metres"
    )]
    let at = (v / HOMES_CELL_M).floor() as i64;
    at
}

/// The buildings of the places, bucketed, so that the segments of a road or a path near one are found fast.
struct Homes {
    cells: BTreeMap<(i64, i64), Vec<(usize, Rect)>>,
}

impl Homes {
    /// `places` pairs a place with the outline of one of its buildings, in the metres the question is asked in.
    fn new(places: &[(usize, Rect)]) -> Homes {
        let mut cells: BTreeMap<(i64, i64), Vec<(usize, Rect)>> = BTreeMap::new();
        for &(place, rect) in places {
            // the walls of the building, cell by cell: the question is one of the wall to the place, so a building
            // whose middle is two cells away can still be near it
            let corners = rect.corners();
            if !corners.iter().all(|&(x, y)| {
                x.abs() <= naves_core::flat::LIMIT && y.abs() <= naves_core::flat::LIMIT
            }) {
                continue;
            }
            let mut low = (f64::INFINITY, f64::INFINITY);
            let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for &(x, y) in &corners {
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            for cx in homes_cell(low.0)..=homes_cell(high.0) {
                for cy in homes_cell(low.1)..=homes_cell(high.1) {
                    cells.entry((cx, cy)).or_default().push((place, rect));
                }
            }
        }
        Homes { cells }
    }

    /// The place whose building is nearest to `p`, if one is no further than a road serves a building.
    fn near(&self, p: Point) -> Option<usize> {
        let (x, y) = (homes_cell(p.0), homes_cell(p.1));
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(place, rect) in self.cells.get(&(x + dx, y + dy)).into_iter().flatten() {
                    let away = rect.distance(p);
                    if away <= HOMES_CELL_M && best.is_none_or(|(own, _)| away < own) {
                        best = Some((away, place));
                    }
                }
            }
        }
        best.map(|(_, place)| place)
    }
}

/// The metres of `lines` near the buildings of each place, counted for every piece of a line whose middle lies no
/// further than a road serves a building. `scale` takes the lines from the map to reality, where a map metre is `scale`
/// real metres.
fn metres_near(lines: &[&[Point]], homes: &Homes, scale: f64, places: usize) -> Vec<f64> {
    let mut metres = vec![0.0; places];
    for line in lines {
        for pair in line.windows(2) {
            let &[a, b] = pair else { continue };
            let (a, b) = ((a.0 / scale, a.1 / scale), (b.0 / scale, b.1 / scale));
            let middle = (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1));
            if let Some(place) = homes.near(middle)
                && let Some(slot) = metres.get_mut(place)
            {
                *slot += (b.0 - a.0).hypot(b.1 - a.1);
            }
        }
    }
    metres
}

/// The streets and the paths of every village and town per hectare of its built-up ground: now, after the rules of 6.6,
/// and in reality. A driveway the rules cut counts with all its length: what a cut leaves is not measured here.
fn density_of(
    sites: &[Site],
    plan: &BuildingPlan<'_>,
    graph: &RoadGraph,
    after: &RoadGraph,
    features: &[Feature],
    scale: &Scale,
    settlements: &[Settled],
) -> Vec<Dense> {
    fn roads(of: &RoadGraph) -> Vec<&[Point]> {
        of.stretches
            .iter()
            .filter(|s| s.family.line_kind() == LineKind::Road)
            .map(|s| s.points.as_slice())
            .collect()
    }
    let now = roads(graph);
    let left = roads(after);
    let paths: Vec<&[Point]> = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }))
        .map(|f| f.points.as_slice())
        .collect();
    let paths_left: Vec<&[Point]> = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }))
        .filter(|f| plan.changes.driveways.get(&f.id) != Some(&Extent::Remove))
        .map(|f| f.points.as_slice())
        .collect();
    let mut on_map: Vec<(usize, Rect)> = Vec::new();
    let mut in_reality: Vec<(usize, Rect)> = Vec::new();
    for (at, one) in settlements.iter().enumerate() {
        let Some(group) = plan.groups.get(one.group) else {
            continue;
        };
        for &i in &group.members {
            let Some(site) = sites.get(i) else { continue };
            on_map.push((at, site.rect));
            in_reality.push((at, real_rect(site, scale)));
        }
    }
    let map_homes = Homes::new(&on_map);
    let real_homes = Homes::new(&in_reality);
    let places = settlements.len();
    let streets_now = metres_near(&now, &map_homes, 1.0, places);
    let streets_after = metres_near(&left, &map_homes, 1.0, places);
    let streets_real = metres_near(&now, &real_homes, scale.horizontal, places);
    let paths_now = metres_near(&paths, &map_homes, 1.0, places);
    let paths_after = metres_near(&paths_left, &map_homes, 1.0, places);
    let paths_real = metres_near(&paths, &real_homes, scale.horizontal, places);
    let horizontal = scale.horizontal;
    let at = |v: &[f64], n: usize| v.get(n).copied().unwrap_or(0.0);
    (0..places)
        .filter_map(|n| {
            let one = settlements.get(n)?;
            let group = plan.groups.get(one.group)?;
            let ground = built_up_m2(sites, &group.members, &|_| false);
            let ha = ground / 10_000.0;
            let real_ha = ground / (horizontal * horizontal) / 10_000.0;
            let per = |m: f64, ha: f64| if ha > 0.0 { m / ha } else { 0.0 };
            Some(Dense {
                name: one.name.clone(),
                kind: group.kind,
                ha,
                street: [
                    per(at(&streets_now, n), ha),
                    per(at(&streets_after, n), ha),
                    per(at(&streets_real, n), real_ha),
                ],
                path: [
                    per(at(&paths_now, n), ha),
                    per(at(&paths_after, n), ha),
                    per(at(&paths_real, n), real_ha),
                ],
            })
        })
        .collect()
}

/// The streets and the paths of the places per hectare, by kind, added up over the places: metres over ground.
fn density_rows(dense: &[Dense], kind: GroupKind) -> (f64, [f64; 3], [f64; 3]) {
    let mut ha = 0.0;
    let mut street = [0.0; 3];
    let mut path = [0.0; 3];
    for one in dense.iter().filter(|one| one.kind == kind) {
        ha += one.ha;
        for n in 0..3 {
            if let Some(slot) = street.get_mut(n) {
                *slot += one.street.get(n).copied().unwrap_or(0.0) * one.ha;
            }
            if let Some(slot) = path.get_mut(n) {
                *slot += one.path.get(n).copied().unwrap_or(0.0) * one.ha;
            }
        }
    }
    (ha, street, path)
}

/// The way round each street that rule 6 takes, in map metres.
struct Detour {
    /// The streets of rule 6 that went.
    took: usize,
    /// How many of them leave no way between their two ends once they are gone: dead ends, which lead nowhere.
    stranded: usize,
    /// The ways between the two ends of the others, as map metres and as a multiple of the street that went: their median
    /// and their longest.
    median_m: f64,
    most_m: f64,
    median_times: f64,
    most_times: f64,
}

/// The longest way round that is worth looking for, in map metres: longer than any way round in a place of a few
/// kilometres.
const DETOUR_MOST_M: f64 = 20_000.0;

/// The shortest way from a node to one that ends a street that went, at most `most_m` long; the lengths are not negative,
/// so the bits of one sort it as a number, which a heap of floats alone does not.
fn way(by_node: &BTreeMap<i64, Vec<(i64, f64)>>, from: i64, to: i64, most_m: f64) -> Option<f64> {
    let mut best: BTreeMap<i64, f64> = BTreeMap::from([(from, 0.0)]);
    let mut waiting = BinaryHeap::from([Reverse((0.0_f64.to_bits(), from))]);
    let mut done: BTreeSet<i64> = BTreeSet::new();
    while let Some(Reverse((_, node))) = waiting.pop() {
        if !done.insert(node) {
            continue;
        }
        let Some(&so_far) = best.get(&node) else {
            continue;
        };
        if node == to {
            return Some(so_far);
        }
        for &(other, length) in by_node.get(&node).into_iter().flatten() {
            let length = so_far + length;
            if length > most_m || done.contains(&other) {
                continue;
            }
            if best.get(&other).is_none_or(|&was| length < was) {
                best.insert(other, length);
                waiting.push(Reverse((length.to_bits(), other)));
            }
        }
    }
    None
}

/// The way round each street that rule 6 takes, along the network that stays, by a search out of one end of it.
fn detours(before: &RoadGraph, after: &RoadGraph, changes: &RoadChanges) -> Detour {
    let mut by_node: BTreeMap<i64, Vec<(i64, f64)>> = BTreeMap::new();
    for s in &after.stretches {
        let length = polyline_length(&s.points);
        by_node.entry(s.start).or_default().push((s.end, length));
        by_node.entry(s.end).or_default().push((s.start, length));
    }
    let mut took = 0;
    let mut stranded = 0;
    let mut ways: Vec<(f64, f64)> = Vec::new();
    for (id, change) in &changes.stretches {
        let Some((rule, Extent::Remove)) = change.extent else {
            continue;
        };
        if !matches!(
            rule,
            RoadRule::StreetNet | RoadRule::DeadEnd | RoadRule::PathApart
        ) {
            continue;
        }
        let Some(s) = before.stretches.iter().find(|s| &s.id == id) else {
            continue;
        };
        took += 1;
        match way(&by_node, s.start, s.end, DETOUR_MOST_M) {
            Some(met) => ways.push((met, met / polyline_length(&s.points).max(1.0))),
            None => stranded += 1,
        }
    }
    let median = |mut v: Vec<f64>| -> f64 {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(f64::total_cmp);
        v.get((v.len() - 1) / 2).copied().unwrap_or(0.0)
    };
    let most = |v: &[f64]| v.iter().copied().fold(0.0_f64, f64::max);
    let metres: Vec<f64> = ways.iter().map(|&(met, _)| met).collect();
    let times: Vec<f64> = ways.iter().map(|&(_, times)| times).collect();
    Detour {
        took,
        stranded,
        median_m: median(metres.clone()),
        most_m: most(&metres),
        median_times: median(times.clone()),
        most_times: most(&times),
    }
}

/// One line of the table of [`Dense`]: the name, the streets and the paths, each as the map has them, as `after` leaves
/// them and as reality has them.
fn print_dense(title: &str, dense: &[Dense], kind: GroupKind, after: &str) {
    println!(
        "\n{title}: name, and the metres of street and of path per hectare of the built-up ground of the place — the map \
         now, {after}, and reality"
    );
    for one in dense.iter().filter(|one| one.kind == kind) {
        println!(
            "  {:<28} streets {:>6.1} {:>6.1} {:>6.1}   paths {:>6.1} {:>6.1} {:>6.1}",
            one.name,
            one.street.first().copied().unwrap_or(0.0),
            one.street.get(1).copied().unwrap_or(0.0),
            one.street.get(2).copied().unwrap_or(0.0),
            one.path.first().copied().unwrap_or(0.0),
            one.path.get(1).copied().unwrap_or(0.0),
            one.path.get(2).copied().unwrap_or(0.0)
        );
    }
    let (ha, street, path) = density_rows(dense, kind);
    if ha > 0.0 {
        println!(
            "  {:<28} streets {:>6.1} {:>6.1} {:>6.1}   paths {:>6.1} {:>6.1} {:>6.1}  ({ha:.1} ha)",
            "all of them",
            street.first().copied().unwrap_or(0.0) / ha,
            street.get(1).copied().unwrap_or(0.0) / ha,
            street.get(2).copied().unwrap_or(0.0) / ha,
            path.first().copied().unwrap_or(0.0) / ha,
            path.get(1).copied().unwrap_or(0.0) / ha,
            path.get(2).copied().unwrap_or(0.0) / ha
        );
    }
}

/// The places whose streets are more than [`STREETS_TIMES`] those of reality per hectare, and what alone is too much
/// already: the roads that stay whatever the houses are, the ways that join them, those of the farms, those of the points
/// of interest (design 6.6, rule 6).
fn print_over(dense: &[Dense], plan: &BuildingPlan<'_>, settlements: &[Settled]) {
    for kind in [GroupKind::Town, GroupKind::Village] {
        let of_kind = dense.iter().filter(|one| one.kind == kind);
        let mut times: Vec<f64> = (of_kind.clone())
            .filter(|one| one.street[2] > 0.0)
            .map(|one| one.street[1] / one.street[2])
            .collect();
        times.sort_by(f64::total_cmp);
        let mut over: Vec<&str> = Vec::new();
        let mut causes: BTreeMap<&'static str, usize> = BTreeMap::new();
        for (one, place) in dense.iter().zip(settlements) {
            if one.kind != kind || one.street[1] <= STREETS_TIMES * one.street[2] + 0.05 {
                continue;
            }
            over.push(&one.name);
            let cause = (plan.streets.iter().find(|net| net.group == place.group)).map_or(
                "no net",
                |net| {
                    let most = STREETS_TIMES * net.real_m;
                    if net.through_m > most {
                        "the roads that stay anyway"
                    } else if net.joined_m > most {
                        "joining them"
                    } else if net.farms_m > most {
                        "the farms at its edge"
                    } else if net.marks_m > most {
                        "the points of interest"
                    } else {
                        "the streets of the houses"
                    }
                },
            );
            *causes.entry(cause).or_default() += 1;
        }
        println!(
            "\n{kind:?}: the streets are {:.2} times those of reality at the median, {:.2} at 10 %, {:.2} at 90 %, and \
             over {STREETS_TIMES} times in {} of {} places; what alone is too much: {causes:?}",
            median(&times),
            percent_of(&times, 10),
            percent_of(&times, 90),
            over.len(),
            of_kind.count()
        );
        if kind == GroupKind::Town {
            println!("  {over:?}");
        }
    }
}

/// The streets of a village or a town on the built map from which no road leads to a main road or out of the place, with
/// their length: every drivable stretch near the buildings of a place, in a part of the network that has no road of class
/// one or two, none that is not near such a building and none that goes on beyond the edge of the map.
fn loose_streets(
    graph: &RoadGraph,
    sites: &[Site],
    kind_of: &[Option<GroupKind>],
) -> Vec<(String, f64)> {
    let homes: Vec<(usize, Rect)> = (sites.iter().zip(kind_of))
        .filter(|(_, kind)| matches!(kind, Some(GroupKind::Village | GroupKind::Town)))
        .map(|(site, _)| (0, site.rect))
        .collect();
    let homes = Homes::new(&homes);
    let length = |s: &Stretch| -> f64 {
        (s.points.windows(2))
            .map(|pair| match pair {
                [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
                _ => 0.0,
            })
            .sum()
    };
    let roads: Vec<(&Stretch, bool)> = (graph.stretches.iter())
        .filter(|s| s.family.line_kind() == LineKind::Road)
        .map(|s| {
            let near = metres_near(&[s.points.as_slice()], &homes, 1.0, 1);
            let inside = 2.0 * near.first().copied().unwrap_or(0.0) >= length(s);
            let main = matches!(s.family, Family::Asf1 | Family::Asf2);
            // a road cut at the edge of the map has a node of ours there, below 0, and goes on beyond it
            let edge = s.start < 0 || s.end < 0;
            (s, inside && !main && !edge)
        })
        .collect();
    let mut at_node: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, (s, _)) in roads.iter().enumerate() {
        at_node.entry(s.start).or_default().push(i);
        at_node.entry(s.end).or_default().push(i);
    }
    let mut reached: BTreeSet<usize> = BTreeSet::new();
    let mut waiting: Vec<usize> = (roads.iter().enumerate())
        .filter(|(_, (_, of_a_place))| !of_a_place)
        .map(|(i, _)| i)
        .collect();
    while let Some(i) = waiting.pop() {
        let Some((s, _)) = roads.get(i).filter(|_| reached.insert(i)) else {
            continue;
        };
        for node in [s.start, s.end] {
            waiting.extend(at_node.get(&node).into_iter().flatten());
        }
    }
    (roads.iter().enumerate())
        .filter(|(i, _)| !reached.contains(i))
        .map(|(_, (s, _))| (s.id.clone(), length(s)))
        .collect()
}

/// Near a road in reality, for [`off_their_road`]: real metres from a wall to the centre line, which is about the 10 m
/// to the edge of a small road that a row keeps at the most, and its half width.
const NEAR_ROAD_M: f64 = 15.0;
/// How much further from every road than in reality a building counts as off its road, in metres.
const OFF_ROAD_M: [f64; 3] = [5.0, 10.0, 20.0];
/// The longest dead end that counts as the way to one building, in map metres.
const DEAD_END_M: f64 = 60.0;
/// A dead end this near the edge of the map goes on beyond it, in map metres.
const MAP_EDGE_M: f64 = 10.0;

/// The distance from `rect` to the nearest of `segments`, infinite where there is none. A segment whose box is no nearer
/// than what was found already is passed over.
fn nearest_road_m(rect: &Rect, segments: &[(Point, Point)]) -> f64 {
    let radius = rect.half.0.hypot(rect.half.1);
    let c = rect.centre;
    let mut best = f64::INFINITY;
    for &(a, b) in segments {
        let out = (a.0.min(b.0) - c.0).max(c.0 - a.0.max(b.0)).max(0.0);
        let up = (a.1.min(b.1) - c.1).max(c.1 - a.1.max(b.1)).max(0.0);
        if out.hypot(up) - radius < best {
            best = best.min(away_from_segment(rect, a, b));
        }
    }
    best
}

/// One building that stands and is near a road in reality: how far its wall is from the centre line of the nearest road
/// in reality and from the nearest one as built, in real and in map metres.
struct AtRoad {
    id: BuildingId,
    kind: Option<GroupKind>,
    landmark: bool,
    real_m: f64,
    built_m: f64,
    at: Point,
}

/// The buildings that stand and that [`NEAR_ROAD_M`] of a road lie at in reality, the furthest off its road first. In
/// reality every road of OpenStreetMap counts, also one the plan took; in the game those that were built.
fn off_their_road(
    inputs: &Inputs,
    plan: &BuildingPlan<'_>,
    kind_of: &[Option<GroupKind>],
    rects: &[(BuildingId, Rect)],
    around: &Surroundings,
    scale: &Scale,
) -> Vec<AtRoad> {
    let pairs = |line: &[Point], by: f64| -> Vec<(Point, Point)> {
        line.windows(2)
            .filter_map(|pair| match *pair {
                [a, b] => Some(((a.0 / by, a.1 / by), (b.0 / by, b.1 / by))),
                _ => None,
            })
            .collect()
    };
    let real: Vec<(Point, Point)> = (inputs.graph.stretches.iter())
        .filter(|s| s.drivable && !s.tunnel)
        .flat_map(|s| pairs(&s.points, scale.horizontal))
        .collect();
    let built: Vec<(Point, Point)> = (around.lines.iter())
        .filter(|line| line.kind == MapKind::Road)
        .flat_map(|line| line.built.iter().flat_map(|run| pairs(run, 1.0)))
        .collect();
    let mut stands: BTreeMap<BuildingId, Vec<Rect>> = BTreeMap::new();
    for (id, rect) in rects {
        stands.entry(*id).or_default().push(*rect);
    }
    let mut found: Vec<AtRoad> = Vec::new();
    for (i, site) in inputs.read.sites.iter().enumerate() {
        let Some(parts) = stands.get(&site.id) else {
            continue;
        };
        let real_m = nearest_road_m(&real_rect(site, scale), &real);
        if real_m > NEAR_ROAD_M {
            continue;
        }
        found.push(AtRoad {
            id: site.id,
            kind: kind_of.get(i).copied().flatten(),
            landmark: plan.roles.get(i) == Some(&Role::Landmark),
            real_m,
            built_m: (parts.iter())
                .map(|rect| nearest_road_m(rect, &built))
                .fold(f64::INFINITY, f64::min),
            at: parts.first().map_or((0.0, 0.0), |rect| rect.centre),
        });
    }
    found.sort_by(|a, b| {
        (b.built_m - b.real_m)
            .total_cmp(&(a.built_m - a.real_m))
            .then_with(|| a.id.cmp(&b.id))
    });
    found
}

/// Prints [`off_their_road`]: how many of them stand more than each of [`OFF_ROAD_M`] further off, by kind of group, and
/// the worst.
fn print_off_their_road(found: &[AtRoad]) {
    let off = |one: &AtRoad, by: f64| one.built_m - one.real_m > by;
    println!(
        "\nthe buildings near a road in reality, by kind of group: how many stand, and how many further off by"
    );
    for kind in [
        GroupKind::Single,
        GroupKind::Farm,
        GroupKind::Village,
        GroupKind::Town,
    ] {
        let of: Vec<&AtRoad> = found.iter().filter(|one| one.kind == Some(kind)).collect();
        let counts: Vec<String> = (OFF_ROAD_M.iter())
            .map(|&by| {
                let marks = of.iter().filter(|one| one.landmark && off(one, by)).count();
                let all = of.iter().filter(|one| off(one, by)).count();
                format!("{by:.0} m: {all} (landmarks {marks})")
            })
            .collect();
        println!("  {kind:?}: {} stand; {}", of.len(), counts.join(", "));
    }
    for one in found.iter().take(WORST) {
        println!(
            "  {} {:?} at {:.0}/{:.0}: {:.1} m in reality, {:.1} m in the game",
            name_of(one.id),
            one.kind,
            one.at.0,
            one.at.1,
            one.real_m,
            one.built_m
        );
    }
}

/// The short dead ends that lead to a building in reality and to none in the game: a road of at most [`DEAD_END_M`] map
/// metres with an end that no other road shares, a building of OpenStreetMap within [`NEAR_ROAD_M`] real metres of that
/// end, and nothing that stands within those metres and the real distance of the end as built ([`built_end`]). An end that
/// was not built is none. How many of them lead to a building in reality at all, and those that lead nowhere by their
/// end as built, with the building.
fn empty_dead_ends(
    graph: &RoadGraph,
    sites: &[Site],
    rects: &[(BuildingId, Rect)],
    around: &Surroundings,
    scale: &Scale,
    map_m: f64,
) -> (usize, Vec<(Point, BuildingId)>) {
    let roads: Vec<&Stretch> = (graph.stretches.iter())
        .filter(|s| s.family.line_kind() == LineKind::Road)
        .collect();
    let mut ends: BTreeMap<i64, usize> = BTreeMap::new();
    for s in &roads {
        *ends.entry(s.start).or_default() += 1;
        *ends.entry(s.end).or_default() += 1;
    }
    let mut all = 0;
    let mut empty = Vec::new();
    for s in roads {
        if !s.drivable || polyline_length(&s.points) > DEAD_END_M {
            continue;
        }
        let (Some(&first), Some(&last)) = (s.points.first(), s.points.last()) else {
            continue;
        };
        let ways = s.made_of();
        for (node, end, other) in [(s.start, first, last), (s.end, last, first)] {
            if ends.get(&node) != Some(&1) {
                continue;
            }
            let edge = end.0.min(end.1).min(map_m - end.0).min(map_m - end.1);
            if edge < MAP_EDGE_M {
                continue;
            }
            let real_end = (end.0 / scale.horizontal, end.1 / scale.horizontal);
            let nearest = (sites.iter())
                .map(|site| (away_from(&real_rect(site, scale), real_end), site.id))
                .filter(|(away, _)| *away <= NEAR_ROAD_M)
                .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let Some((away, id)) = nearest else {
                continue;
            };
            let Some(built) = built_end(around, &ways, end, other) else {
                continue;
            };
            all += 1;
            if !(rects.iter()).any(|(_, rect)| away_from(rect, built) <= NEAR_ROAD_M + away) {
                empty.push((built, id));
            }
        }
    }
    (all, empty)
}

/// Where the dead end `end` of a road of the OpenStreetMap ways `ways` whose other end is `other`, both as planned, was
/// built: the nearest end of a run of one of those ways. `None` where that is nearer to the other end, as where nothing or
/// only the first half of the road was built.
fn built_end(around: &Surroundings, ways: &[i64], end: Point, other: Point) -> Option<Point> {
    let apart = |a: Point, b: Point| (a.0 - b.0).hypot(a.1 - b.1);
    // the id of a line is `osm/way/<way>/<part>`, and `user/way/<n>/<part>` of a road the user drew
    let of_way = |line: &BuiltLine| {
        let mut parts = line.id.split('/');
        let (source, way) = (parts.next(), parts.nth(1));
        let way = way.and_then(|way| match source {
            Some("user") => ElementId::User(way.parse().ok()?).raw(),
            _ => way.parse().ok(),
        });
        way.is_some_and(|way: i64| ways.contains(&way))
    };
    (around.lines.iter())
        .filter(|line| line.kind == MapKind::Road && of_way(line))
        .flat_map(|line| &line.built)
        .flat_map(|run| [run.first(), run.last()])
        .flatten()
        .copied()
        .min_by(|a, b| apart(*a, end).total_cmp(&apart(*b, end)))
        .filter(|&built| apart(built, end) < apart(built, other))
}

/// The buildings whose outline lies over a road as it was built, with the road and how deep: a second opinion to
/// [`check_built`], from the lines of the roads and their width instead of the ground the placing keeps free.
fn over_roads(
    rects: &[(BuildingId, Rect)],
    around: &Surroundings,
) -> Vec<(BuildingId, String, f64)> {
    let mut out = Vec::new();
    for line in (around.lines.iter()).filter(|line| line.kind == MapKind::Road) {
        for pair in line.built.iter().flat_map(|run| run.windows(2)) {
            let [a, b] = *pair else { continue };
            for (id, rect) in rects {
                let reach = line.half_width_m + rect.half.0.hypot(rect.half.1);
                let c = rect.centre;
                if c.0 < a.0.min(b.0) - reach
                    || c.0 > a.0.max(b.0) + reach
                    || c.1 < a.1.min(b.1) - reach
                    || c.1 > a.1.max(b.1) + reach
                {
                    continue;
                }
                let away_m = away_from_segment(rect, a, b);
                if line.half_width_m - away_m <= OVER_ROAD_M {
                    continue;
                }
                // the width of a line is that of its widest piece, often a junction somewhere else on it
                let middle = (a.0.midpoint(b.0), a.1.midpoint(b.1));
                let deep_m = half_at(around, middle).unwrap_or(line.half_width_m) - away_m;
                if deep_m > OVER_ROAD_M {
                    out.push((*id, line.id.clone(), deep_m));
                }
            }
        }
    }
    out.sort_by(|a, b| {
        (a.0, &a.1)
            .cmp(&(b.0, &b.1))
            .then_with(|| b.2.total_cmp(&a.2))
    });
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

/// Half the width of the widest road piece whose middle line runs through `at`; none on a bridge, which keeps no strip.
fn half_at(around: &Surroundings, at: Point) -> Option<f64> {
    (around.kept.iter())
        .filter(|shape| shape.kind == KeepKind::Road)
        .filter_map(|shape| match &shape.outline {
            Outline::Strip { line, half_m } => (line.windows(2))
                .any(|w| matches!(w, &[a, b] if segment_distance(at, a, b) < OVER_ROAD_M))
                .then_some(*half_m),
            Outline::Ring { .. } => None,
        })
        .max_by(f64::total_cmp)
}

/// The surroundings of the models the user put in the map, in map metres, and of nothing else: the objects no generated
/// one made, and the generated ones an edit replaced. A road, a path or a lot is not among them, and none of them keeps
/// the ground in front of a door free of its own.
fn user_models(out: &Generated, edits: &ObjectEdits) -> Surroundings {
    let replaced: BTreeMap<&ObjectId, &str> = edits
        .objects
        .iter()
        .filter_map(|edit| match &edit.edit {
            ObjectAction::Replaced { model } => Some((&edit.object, model.as_str())),
            _ => None,
        })
        .collect();
    let outlines: Vec<Vec<Point>> = out
        .objects
        .iter()
        .zip(&out.footprints)
        .filter(|(object, _)| by_the_user(object, &replaced))
        .map(|(_, outline)| outline.clone())
        .collect();
    area_surroundings(&[], &[], &outlines)
}

/// Whether `object` is a model the user put: one no generated object made, or one an edit gave another model.
fn by_the_user(object: &PlacedObject, replaced: &BTreeMap<&ObjectId, &str>) -> bool {
    match object.id.as_ref() {
        None => true,
        Some(id) => replaced.get(id) == Some(&object.model.as_str()),
    }
}

/// A building that stands, for the figures of the look.
struct Stands<'a> {
    site: &'a Site,
    model: &'a BuildingModel,
    at: Point,
}

/// The `count` of `all` nearest to `of` with their distances, `of` itself left out.
fn nearest<'s, 'a>(
    all: &[&'s Stands<'a>],
    of: &Stands<'a>,
    count: usize,
) -> Vec<(f64, &'s Stands<'a>)> {
    let mut found: Vec<(f64, &Stands<'a>)> = (all.iter())
        .filter(|one| one.site.id != of.site.id)
        .map(|one| ((one.at.0 - of.at.0).hypot(one.at.1 - of.at.1), *one))
        .collect();
    found.sort_by(|a, b| (a.0.total_cmp(&b.0)).then(a.1.site.id.cmp(&b.1.site.id)));
    found.truncate(count);
    found
}

/// Whether the building is a hut of the mountains by its tags.
fn is_mountain_hut(site: &Site) -> bool {
    std::iter::once(&site.tags).chain(&site.inside).any(|tags| {
        matches!(
            tags.get("tourism").map(String::as_str),
            Some("alpine_hut" | "wilderness_hut")
        )
    })
}

/// The figures of the houses that fit their place and each other (design 2027-01-02, parts 1 and 2).
fn look_figures(
    sites: &[Site],
    index: &BTreeMap<BuildingId, usize>,
    built: &BuildingsBuilt,
    by_path: &BTreeMap<&str, &BuildingModel>,
) -> Vec<Judged> {
    let all: Vec<Stands<'_>> = built
        .buildings
        .iter()
        .filter(|building| building.slot == 0)
        .filter_map(|building| {
            Some(Stands {
                site: sites.get(*index.get(&building.id)?)?,
                model: by_path.get(building.model.as_str())?,
                at: building.at,
            })
        })
        .collect();
    look_of(&all)
}

/// [`look_figures`] of buildings that stand, or that would where OpenStreetMap has them.
fn look_of(all: &[Stands<'_>]) -> Vec<Judged> {
    let all: Vec<&Stands<'_>> = all.iter().collect();
    let mut figures = purpose_figures(&all);
    figures.extend(hut_figures(&all));
    figures.push(storey_figure(&all));
    figures.push(set_figure(&all));
    figures.push(Figure::plain("buildings that stand", all.len().to_string()));
    (figures.into_iter())
        .map(|figure| Judged { figure, about: &[] })
        .collect()
}

/// The models made for one thing that stand for another.
fn purpose_figures(all: &[&Stands<'_>]) -> Vec<Figure> {
    let mut by_model: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut radio, mut other) = (0_usize, 0_usize);
    for one in all {
        match one.model.purpose {
            Some(purpose) if !purposes(one.site).contains(&purpose) => {
                *by_model.entry(file_name(one.model)).or_default() += 1;
                if purpose == Purpose::Radio {
                    radio += 1;
                } else {
                    other += 1;
                }
            }
            _ => {}
        }
    }
    println!("\nmodels made for one thing that stand for another: {by_model:?}");
    vec![
        Figure::none_of("radio stations that are none", radio),
        Figure::none_of(
            "other models made for one thing that stand for another",
            other,
        ),
    ]
}

/// The buildings that are more than a storey higher than their own tag says. A church and a castle are as high as they are,
/// and a tag that is no number says nothing.
fn storey_figure(all: &[&Stands<'_>]) -> Figure {
    let levels =
        |site: &Site| -> Option<f64> { site.tags.get("building:levels")?.trim().parse().ok() };
    let tagged: Vec<(f64, &&Stands<'_>)> = (all.iter())
        .filter(|one| {
            !matches!(
                one.model.category,
                Category::Church | Category::Chapel | Category::Castle | Category::Station
            )
        })
        .filter_map(|one| Some((levels(one.site)?, one)))
        .collect();
    let higher = (tagged.iter())
        .filter(|(levels, one)| f64::from(one.model.storeys) > levels.round().max(1.0) + 1.0)
        .count();
    Figure::at_most(
        "buildings more than a storey higher than building:levels",
        higher,
        tagged.len(),
        HIGHER_PCT,
    )
}

/// The huts of the mountains, and the camp houses among other buildings.
fn hut_figures(all: &[&Stands<'_>]) -> Vec<Figure> {
    let huts: Vec<&&Stands<'_>> = all.iter().filter(|one| is_mountain_hut(one.site)).collect();
    let fits_a_hut = |one: &Stands<'_>| {
        one.model.category == Category::Hut || one.model.set == Some(HouseSet::Timber)
    };
    for one in &huts {
        println!(
            "  the hut {} of {:.0} m2 is {}{}",
            name_of(one.site.id),
            one.site.area_m2,
            file_name(one.model),
            if fits_a_hut(one) {
                ""
            } else {
                ", which is none"
            }
        );
    }
    let crowded = (all.iter())
        .filter(|one| one.model.places.contains(&PlaceKind::Camp) && !one.site.setting.camp)
        .filter(|one| {
            let fourth = nearest(all, one, 4);
            fourth
                .get(3)
                .is_some_and(|(away_m, _)| *away_m <= CAMP_ALONE_M)
        })
        .count();
    let mut figures = vec![Figure::none_of(
        "camp houses off a camp site with four buildings or more within 100 m",
        crowded,
    )];
    if !huts.is_empty() {
        figures.push(Figure::at_least(
            "huts of the mountains that stand as a hut or a wooden house",
            huts.iter().filter(|one| fits_a_hut(one)).count(),
            huts.len(),
            100.0,
        ));
    }
    figures
}

/// The dwellings with the houses of three sets and more around them.
fn set_figure(all: &[&Stands<'_>]) -> Figure {
    let dwellings: Vec<&Stands<'_>> = (all.iter().copied())
        .filter(|one| one.model.set.is_some())
        .collect();
    let mixed = (dwellings.iter())
        .filter(|one| {
            let sets: BTreeSet<Option<HouseSet>> = (nearest(&dwellings, one, 5).iter())
                .map(|(_, other)| other.model.set)
                .collect();
            sets.len() >= 3
        })
        .count();
    let mut by_set: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    for one in &dwellings {
        let of_set = by_set
            .entry(one.model.set.map_or("", HouseSet::id))
            .or_default();
        *of_set.entry(file_name(one.model)).or_default() += 1;
    }
    println!("the dwellings that stand, by set and model:");
    for (set, models) in by_set {
        println!(
            "  {set:<9} {:>5}  {models:?}",
            models.values().sum::<usize>()
        );
    }
    Figure::at_most(
        "dwellings whose 5 nearest are of 3 sets or more",
        mixed,
        dwellings.len(),
        MIXED_PCT,
    )
}

/// Writes what every chosen building is and became to `file`, a line for each (see `--choices`).
fn write_choices(
    file: &Path,
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    kind_of: &[Option<GroupKind>],
    built: &BuildingsBuilt,
) -> Result<()> {
    let standing: BTreeMap<BuildingId, &str> = (built.buildings.iter())
        .filter(|building| building.slot == 0)
        .map(|building| (building.id, building.model.as_str()))
        .collect();
    let mut text = String::new();
    for one in plan.chosen.iter().flatten() {
        let Some(site) = sites.get(one.site) else {
            continue;
        };
        let (long, short) = size(site.rect.half);
        let chosen = match &one.built {
            Some(Built::Model(model)) => file_name(model).to_string(),
            Some(Built::Palace(parts)) => format!("a palace of {}", parts.len()),
            None => String::new(),
        };
        let stands = standing.get(&site.id).copied().unwrap_or_default();
        let said = |tags: &BTreeMap<String, String>| {
            (tags.iter())
                .filter(|(key, _)| !QUIET_TAGS.iter().any(|quiet| key.starts_with(quiet)))
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let tags: Vec<String> = (std::iter::once(said(&site.tags)))
            .chain(
                site.inside
                    .iter()
                    .map(|inside| format!("inside: {}", said(inside))),
            )
            .collect();
        writeln!(
            text,
            "{}\t{}\t{}\t{:?}\t{}\t{long:.1} x {short:.1}\t{chosen}\t{}\t{}",
            name_of(site.id),
            kind_name(kind_of.get(one.site).copied().flatten()),
            one.group,
            one.role,
            one.category.id(),
            stands.rsplit('\\').next().unwrap_or_default(),
            tags.join(" | ")
        )?;
    }
    std::fs::write(file, text)?;
    Ok(())
}

/// The judge of design 8: one build of the map without the buildings, the plan and the placing as the stage does
/// them, one table of figures against what design 8 wants, one line for every town and every village, the split of
/// every figure that misses, and with a picture dir the pictures from above.
///
/// It is a measurement and not a gate: nothing here changes a rule, a constant or what the library answers, and a
/// figure that misses is reported with its cause.
#[expect(
    clippy::too_many_lines,
    reason = "a developer tool: one measurement of a whole map in one place"
)]
fn judge(
    dir: &Path,
    pictures: Option<&Path>,
    choices: Option<&Path>,
    names: &[String],
) -> Result<()> {
    let project = Project::load(dir)?;
    let tools = Tools::locate()?;
    let data = project_data(dir, &project)?.ok_or("the project lists no OpenStreetMap data")?;
    let frame = MapGeo::new(&project)?;
    println!(
        "{}: {:.0} real metres at 1:{:.0}, {:.0} map metres, {} terrain cells of {:.1} m",
        project.name,
        project.map_size_m() / project.scale.horizontal,
        1.0 / project.scale.horizontal,
        project.map_size_m(),
        project.grid.terrain_size,
        project.map_size_m() / f64::from(project.grid.terrain_size)
    );
    let inputs = inputs(dir, &project, &data, &frame)?;
    let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
    let stages = Stages {
        small_streets: true,
        water: true,
        keep_surroundings: true,
        ..Stages::NO_PLANTS
    };
    let catalog = BuildingCatalog::open(&tools.dayz_server, &tools.cache_dir)?;
    let models = catalog.models();
    // no building of this map is edited by hand: the figures are those of the rules alone
    let user = UserSites::default();
    let plan = &plan_of(&inputs, &project, models, &user, cell_m);
    // the roads as this plan leaves them: a map with every road would hold the houses off streets that are not there
    eprintln!("building the map with the roads of the plan, without the buildings");
    let started = Instant::now();
    let out = generate_changed(dir, &project, &tools, stages, &plan.changes, &|_| {})?;
    println!("map built in {:.0} s", started.elapsed().as_secs_f64());
    let around = out.surroundings.as_ref().ok_or("no surroundings")?;
    let sites = &inputs.read.sites;
    let index: BTreeMap<BuildingId, usize> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| (site.id, i))
        .collect();
    let mut kind_of: Vec<Option<GroupKind>> = vec![None; sites.len()];
    for group in &plan.groups {
        for &i in &group.members {
            if let Some(slot) = kind_of.get_mut(i) {
                *slot = Some(group.kind);
            }
        }
    }
    let fixed = held_ground(&out.heightmap, around);
    let after = apply(&inputs.graph, &plan.changes);
    let followers = Followers::new(around);
    let started = Instant::now();
    let built = place(&PlaceInput {
        climate: project.climate,
        plan,
        sites: &inputs.read,
        models,
        around,
        graph: &after,
        followers: &followers,
        scale: &project.scale,
        base: &out.heightmap,
        fixed: &fixed,
        map_m: project.map_size_m(),
        stop: &Stop::NEVER,
    })?;
    let place_s = started.elapsed().as_secs_f64();
    println!(
        "place: {place_s:.1} s: the user's {:.2}, the points of interest {:.2}, the singles and farms {:.2}, the \
         sides {:.2}, the yards {:.2}, the outbuildings {:.2}, the last resort {:.2}",
        built.took_s.user,
        built.took_s.marks,
        built.took_s.farms,
        built.took_s.sides,
        built.took_s.yards,
        built.took_s.outbuildings,
        built.took_s.last_resort
    );
    let standing: BTreeSet<BuildingId> = built.buildings.iter().map(|b| b.id).collect();

    // no fault of the check, and no two outlines on the same ground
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
    let clashes = overlaps(&built);
    for (one, other, shared) in clashes.iter().take(WORST) {
        println!(
            "  {} and {} share {shared:.2} m2",
            name_of(*one),
            name_of(*other)
        );
    }
    if !faults.is_empty() {
        println!("  the faults by kind: {by_fault:?}");
    }

    // what the build would tell of the buildings it placed, worked out here and not by a second build
    let pads = pads_moved(&out.heightmap, &built.heightmap, &built.buildings);
    let placed_models = user_models(&out, &ObjectEdits::load(dir)?);
    let found = findings(&FindingsInput {
        plan,
        sites,
        built: &built,
        faults: &faults,
        around,
        placed: &placed_models,
        pads: &pads,
        user: &user,
        map_m: project.map_size_m(),
    });
    let checks = found
        .iter()
        .filter(|violation| violation.rule == Rule::BuildingCheck)
        .count();
    let mut other_findings: BTreeMap<String, usize> = BTreeMap::new();
    for violation in found.iter().filter(|one| one.rule != Rule::BuildingCheck) {
        *other_findings
            .entry(violation.rule.id().to_string())
            .or_default() += 1;
    }

    let mut judged: Vec<Judged> = Vec::new();
    judged.push(Judged {
        figure: Figure::none_of("faults of the check", faults.len()),
        about: &[],
    });
    judged.push(Judged {
        figure: Figure::none_of(
            "outlines of two buildings on the same ground",
            clashes.len(),
        ),
        about: &[],
    });
    judged.push(Judged {
        figure: Figure::none_of("findings building_check", checks),
        about: &[],
    });

    // the farms and the hamlets keep their buildings
    let (farm_now, farm_all) = kept_of(&[GroupKind::Farm], sites, &kind_of, &standing);
    let (single_now, single_all) = kept_of(&[GroupKind::Single], sites, &kind_of, &standing);
    let (small_now, small_all) = kept_of(
        &[GroupKind::Farm, GroupKind::Single],
        sites,
        &kind_of,
        &standing,
    );
    judged.push(Judged {
        figure: Figure::plain(
            "farm groups: buildings standing",
            format!(
                "{farm_now} of {farm_all} = {:.0} %",
                share_of(farm_now, farm_all)
            ),
        ),
        about: &[],
    });
    judged.push(Judged {
        figure: Figure::plain(
            "single buildings: standing",
            format!(
                "{single_now} of {single_all} = {:.0} %",
                share_of(single_now, single_all)
            ),
        ),
        about: &[],
    });
    judged.push(Judged {
        figure: Figure::at_least(
            "farms and hamlets: buildings standing",
            small_now,
            small_all,
            FARM_KEPT_PCT,
        ),
        about: &[GroupKind::Single, GroupKind::Farm],
    });

    // the landmarks
    let marks: Vec<usize> = (0..sites.len())
        .filter(|&i| plan.roles.get(i).copied() == Some(Role::Landmark))
        .collect();
    let mark_chosen = marks
        .iter()
        .filter(|&&i| plan.chosen.get(i).is_some_and(Option::is_some))
        .count();
    let mark_now = marks
        .iter()
        .filter(|&&i| sites.get(i).is_some_and(|site| standing.contains(&site.id)))
        .count();
    judged.push(Judged {
        figure: Figure::plain(
            "landmarks: chosen",
            format!("{mark_chosen} of {}", marks.len()),
        ),
        about: &[],
    });
    judged.push(Judged {
        figure: Figure::at_least(
            "landmarks: standing",
            mark_now,
            marks.len(),
            LANDMARK_KEPT_PCT,
        ),
        about: &[
            GroupKind::Single,
            GroupKind::Farm,
            GroupKind::Village,
            GroupKind::Town,
        ],
    });

    // the ground the houses of a town and of a village cover
    let named_places = places_of(&data, &frame, &project);
    let settlements = settled(plan, sites, &built, &project, &named_places);
    let kind_of_group = |one: &Settled| plan.groups.get(one.group).map(|group| group.kind);
    let mut towns: Vec<&Settled> = settlements
        .iter()
        .filter(|one| kind_of_group(one) == Some(GroupKind::Town))
        .collect();
    let mut villages: Vec<&Settled> = settlements
        .iter()
        .filter(|one| kind_of_group(one) == Some(GroupKind::Village))
        .collect();
    towns.sort_by(|a, b| b.read.cmp(&a.read).then_with(|| a.name.cmp(&b.name)));
    villages.sort_by(|a, b| b.read.cmp(&a.read).then_with(|| a.name.cmp(&b.name)));
    let in_the_bounds = |one: &Settled| (COVERED_PCT.0..=COVERED_PCT.1).contains(&one.standing_pct);
    let towns_covered = towns.iter().filter(|one| in_the_bounds(one)).count();
    let villages_covered = villages.iter().filter(|one| in_the_bounds(one)).count();
    println!(
        "\nthe towns: name, buildings read, chosen, standing, and the share of the built-up ground that the outlines \
         of the chosen cover and that the outlines of the standing ones cover"
    );
    for one in &towns {
        println!(
            "  {:<28} {:>5} {:>6} {:>6}   planned {:>5.1} %, standing {:>5.1} %",
            one.name, one.read, one.chosen, one.standing, one.planned_pct, one.standing_pct
        );
    }
    println!("\nthe villages, the same");
    for one in &villages {
        println!(
            "  {:<28} {:>5} {:>6} {:>6}   planned {:>5.1} %, standing {:>5.1} %",
            one.name, one.read, one.chosen, one.standing, one.planned_pct, one.standing_pct
        );
    }
    judged.push(Judged {
        figure: Figure::at_least(
            "towns whose standing buildings cover 14 to 17 % of their ground",
            towns_covered,
            towns.len(),
            50.0,
        ),
        about: &[GroupKind::Town],
    });
    judged.push(Judged {
        figure: Figure::plain(
            "villages the same (no goal)",
            format!(
                "{villages_covered} of {} = {:.0} %",
                villages.len(),
                share_of(villages_covered, villages.len())
            ),
        ),
        about: &[],
    });

    // the houses beside a small street: square to it, and not with their back to it
    let small: BTreeSet<&str> = inputs
        .features
        .iter()
        .filter(|feature| is_small_street(&feature.kind))
        .map(|feature| feature.id.as_str())
        .collect();
    let small_lines: Vec<(String, Vec<&[Point]>)> = around
        .lines
        .iter()
        .filter(|line| line.kind == MapKind::Road && small.contains(line.id.as_str()))
        .map(|line| {
            (
                line.id.clone(),
                line.built.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            )
        })
        .collect();
    let streets: Vec<&[Point]> = small_lines
        .iter()
        .flat_map(|(_, runs)| runs.iter().copied())
        .collect();
    let by_path: BTreeMap<&str, &BuildingModel> = models
        .iter()
        .map(|model| (model.path.as_str(), model))
        .collect();
    // the stretches of the roads as the plan leaves them, by id, for the street of a foot
    let stretches: BTreeMap<&str, &Stretch> = after
        .stretches
        .iter()
        .map(|stretch| (stretch.id.as_str(), stretch))
        .collect();
    let mut cross_tab: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut beside, mut square, mut back, mut without_doors) =
        (0_usize, 0_usize, 0_usize, 0_usize);
    let mut by_distance: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let mut square_misses: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut back_misses: BTreeMap<&'static str, usize> = BTreeMap::new();
    for building in &built.buildings {
        // the first part of a palace is the building; the other parts are no building of their own
        if building.slot != 0 {
            continue;
        }
        let Some(&i) = index.get(&building.id) else {
            continue;
        };
        if plan.roles.get(i).copied() != Some(Role::Main)
            || !matches!(
                kind_of.get(i).copied().flatten(),
                Some(GroupKind::Village | GroupKind::Town)
            )
        {
            continue;
        }
        let Some(model) = by_path.get(building.model.as_str()) else {
            continue;
        };
        let rect = footprint(
            &model.shape,
            centre_at(&model.shape, building.at, building.yaw),
            building.yaw,
        );
        let Some(near) = street_near(&rect, &streets) else {
            continue;
        };
        if near.away_m > BESIDE_STREET_M {
            continue;
        }
        beside += 1;
        let part = part_of(plan, i);
        let ok = square_to(&rect, near.along, SQUARE_DEG);
        let bucket = band_of(near.away_m);
        let entry = by_distance.entry(bucket).or_default();
        entry.0 += 1;
        entry.1 += usize::from(ok);
        {
            // is it square to its own street, the stretch of its foot as the plan leaves it?
            let own = plan.feet.get(i).and_then(Option::as_ref).and_then(|foot| {
                let stretch = stretches.get(foot.side.stretch.as_str())?;
                let at = point_along(&stretch.points, foot.along_m);
                let mut best: Option<(f64, Point)> = None;
                for pair in stretch.points.windows(2) {
                    let [a, b] = *pair else { continue };
                    let length = (b.0 - a.0).hypot(b.1 - a.1);
                    if length <= 0.0 {
                        continue;
                    }
                    let (_, away) = nearest_on_segment(at, a, b);
                    if best.as_ref().is_none_or(|(near, _)| away < *near) {
                        best = Some((away, ((b.0 - a.0) / length, (b.1 - a.1) / length)));
                    }
                }
                best.map(|(_, dir)| square_to(&rect, dir, SQUARE_DEG))
            });
            let own = match own {
                None => "no foot",
                Some(true) => "square to its own stretch",
                Some(false) => "off its own stretch",
            };
            let key: &'static str = match (ok, own) {
                (true, "square to its own stretch") => "square to both",
                (true, _) => "square to the nearest only",
                (false, "square to its own stretch") => "off the nearest, square to its own",
                _ => "off both",
            };
            *cross_tab.entry(key).or_default() += 1;
        }
        if ok {
            square += 1;
        } else {
            *square_misses.entry(part).or_default() += 1;
        }
        if building.fronts.is_empty() {
            without_doors += 1;
            continue;
        }
        let towards = (near.at.0 - rect.centre.0, near.at.1 - rect.centre.1);
        if back_to(&building.fronts, &rect, towards) {
            back += 1;
            *back_misses.entry(part).or_default() += 1;
        }
    }
    judged.push(Judged {
        figure: Figure::at_least(
            "main buildings of villages and towns within 25 m of a small street, a wall square to it within 10 \
             degrees",
            square,
            beside,
            SQUARE_PCT,
        ),
        about: &[GroupKind::Village, GroupKind::Town],
    });
    judged.push(Judged {
        figure: Figure::at_least(
            "the same, not with the back to the street",
            beside.saturating_sub(back),
            beside,
            FACING_PCT,
        ),
        about: &[GroupKind::Village, GroupKind::Town],
    });
    judged.push(Judged {
        figure: Figure::at_most_s("seconds of place", place_s, PLACE_S),
        about: &[],
    });

    // the streets and the paths of the places: the maintainer's question of 2026-12-29, "still too many streets"
    let dense = density_of(
        sites,
        plan,
        &inputs.graph,
        &after,
        &inputs.features,
        &project.scale,
        &settlements,
    );
    let of_a_place = |site: usize| {
        matches!(
            kind_of.get(site).copied().flatten(),
            Some(GroupKind::Village | GroupKind::Town)
        )
    };
    let in_yards = (sites.iter().enumerate())
        .filter(|(i, site)| of_a_place(*i) && standing.contains(&site.id))
        .filter(|(i, _)| part_of(plan, *i) == "main in a yard")
        .count();
    let reserve = (plan.reserve.iter())
        .filter(|one| (sites.get(one.site)).is_some_and(|site| standing.contains(&site.id)))
        .count();
    let loose = loose_streets(
        out.road_graph.as_ref().ok_or("no road graph")?,
        sites,
        &kind_of,
    );
    for (id, metres) in loose.iter().take(WORST) {
        println!("  {id} of {metres:.0} m hangs on no road that leaves its place");
    }
    let planned = loose_streets(&after, sites, &kind_of);
    let on_roads = over_roads(&rects_of(&built), around);
    for (id, road, deep_m) in on_roads.iter().take(WORST) {
        println!("  {} lies {deep_m:.1} m over {road}", name_of(*id));
    }
    for (name, count) in [
        (
            "streets of a place, as built, on no road that leaves it",
            loose.len(),
        ),
        ("the same in the plan", planned.len()),
        ("buildings over a road as built", on_roads.len()),
    ] {
        judged.push(Judged {
            figure: Figure::none_of(name, count),
            about: &[],
        });
    }
    for (name, count) in [
        ("ordinary houses of villages and towns in a yard", in_yards),
        ("houses of the reserve that stand for others", reserve),
    ] {
        judged.push(Judged {
            figure: Figure::plain(name, count.to_string()),
            about: &[],
        });
    }
    let rects = rects_of(&built);
    let at_road = off_their_road(&inputs, plan, &kind_of, &rects, around, &project.scale);
    for by in OFF_ROAD_M {
        let off = (at_road.iter())
            .filter(|one| one.built_m - one.real_m > by)
            .count();
        judged.push(Judged {
            figure: Figure::plain(
                format!("near a road in reality, over {by:.0} m further from any as built"),
                format!("{off} of {}", at_road.len()),
            ),
            about: &[],
        });
    }
    let (dead_ends, empty) = empty_dead_ends(
        out.road_graph.as_ref().ok_or("no road graph")?,
        sites,
        &rects,
        around,
        &project.scale,
        project.map_size_m(),
    );
    judged.push(Judged {
        figure: Figure::plain(
            "short dead ends to a building, and to none in the game",
            format!("{} of {dead_ends}", empty.len()),
        ),
        about: &[],
    });
    judged.extend(look_figures(sites, &index, &built, &by_path));
    let after_rules = "the map after the rules of 6.6";
    print_dense(
        "the towns, streets and paths",
        &dense,
        GroupKind::Town,
        after_rules,
    );
    print_dense(
        "the villages, the same",
        &dense,
        GroupKind::Village,
        after_rules,
    );
    print_over(&dense, plan, &settlements);
    let around_rules = detours(&inputs.graph, &after, &plan.changes);
    println!(
        "\nthe way round the streets that rule 6 takes: {} went, {} of them leave no second way, and the others leave a \
         way between their two ends of median {:.0} m ({:.1} times the street) and at most {:.0} m ({:.1} times)",
        around_rules.took,
        around_rules.stranded,
        around_rules.median_m,
        around_rules.median_times,
        around_rules.most_m,
        around_rules.most_times
    );

    print_figures(&judged);
    println!(
        "\nof the {beside} houses beside a small street: {square} square to it (off square by part: \
         {square_misses:?}), {back} with their back to it (by part: {back_misses:?}), {without_doors} whose model has \
         no entrance on the ground floor"
    );
    print_off_their_road(&at_road);
    println!(
        "the short dead ends that lead to no building in the game: {} by what became of it",
        empty.len()
    );
    let mut became: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (_, id) in &empty {
        let reason = (built.dropped.iter().find(|(one, _)| one == id)).map(|(_, why)| why.id());
        *became
            .entry(reason.unwrap_or("stands elsewhere"))
            .or_default() += 1;
    }
    println!("  {became:?}");
    for (end, id) in empty.iter().take(WORST) {
        println!("  {:.0}/{:.0} for {}", end.0, end.1, name_of(*id));
    }
    // what the figure of the squares is made of: how near the street is, and the street of their own foot
    println!(
        "  by the distance from their walls to the nearest small street (every five metres: of how many, how many \
         square): {by_distance:?}"
    );
    println!("  against the stretch their own foot names: {cross_tab:?}");
    if !other_findings.is_empty() {
        println!("the other findings of the build: {other_findings:?}");
    }
    println!(
        "sites: {} read, {} chosen, {} standing",
        sites.len(),
        plan.chosen.iter().filter(|one| one.is_some()).count(),
        standing.len()
    );
    for one in &judged {
        if one.figure.met == Some(false) && !one.about.is_empty() {
            print_cause(
                &one.figure.name,
                one.about,
                plan,
                sites,
                &built,
                &kind_of,
                &index,
            );
        }
    }
    if let Some(choices) = choices {
        write_choices(choices, plan, sites, &kind_of, &built)?;
    }
    if let Some(pictures) = pictures {
        write_towns(
            pictures,
            names,
            plan,
            sites,
            &built,
            around,
            &project,
            &named_places,
            &settlements,
            &index,
        )?;
    }
    Ok(())
}

/// The buildings of a picture that do not stand, as outlines at their wish: those the choice left out in the colour
/// of the reason it gave, those it never took thin and light.
#[expect(
    clippy::too_many_arguments,
    reason = "a developer tool: which buildings to draw and where"
)]
fn write_left_out(
    svg: &mut String,
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    built: &BuildingsBuilt,
    standing: &BTreeSet<BuildingId>,
    on: &dyn Fn(Point) -> bool,
    points: &dyn Fn(&[Point]) -> String,
    counts: &mut BTreeMap<&'static str, usize>,
) -> Result<()> {
    for (i, site) in sites.iter().enumerate() {
        if !on(site.rect.centre) || standing.contains(&site.id) {
            continue;
        }
        let chosen = plan.chosen.get(i).is_some_and(Option::is_some);
        let reason = built
            .dropped
            .iter()
            .find(|(id, _)| *id == site.id)
            .map(|(_, reason)| *reason);
        let (colour, width, dashed, words) = match reason {
            Some(DropReason::Density) => (DENSITY_LINE, 0.6, false, "left out for the density"),
            Some(DropReason::NoHeight) => (
                NO_HEIGHT_LINE,
                1.3,
                true,
                "dropped after it was chosen: no ground",
            ),
            Some(DropReason::NoModel) => (
                NO_MODEL_LINE,
                1.3,
                true,
                "dropped after it was chosen: no model",
            ),
            Some(DropReason::UserDeleted) => {
                (DENSITY_LINE, 1.3, true, "dropped: the user took it away")
            }
            Some(DropReason::NoRoom) | None => (
                NO_ROOM_LINE,
                1.3,
                chosen,
                if chosen {
                    "dropped after it was chosen: no room"
                } else {
                    "left out for the density"
                },
            ),
        };
        *counts.entry(words).or_default() += 1;
        let dash = if dashed {
            r#" stroke-dasharray="4 3""#
        } else {
            ""
        };
        writeln!(
            svg,
            r#"<polygon points="{}" fill="none" stroke="{colour}" stroke-width="{width}"{dash}/>"#,
            points(&site.rect.corners())
        )?;
    }
    Ok(())
}

/// So many of the largest places get a picture when the command names none.
const LARGEST: usize = 4;

/// The pictures of [`judge`] (design 8, Task 21 step 3): the places the command names, or the [`LARGEST`] of the map,
/// and the best and the worst of the villages the choice kept at least [`VILLAGE_MOST`] buildings of, each as SVG and as PNG
/// where a converter is there.
#[expect(
    clippy::too_many_arguments,
    reason = "a developer tool: what the pictures are drawn from"
)]
fn write_towns(
    dir: &Path,
    names: &[String],
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    built: &BuildingsBuilt,
    around: &Surroundings,
    project: &Project,
    places: &[Place],
    settlements: &[Settled],
    index: &BTreeMap<BuildingId, usize>,
) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let horizontal = project.scale.horizontal;
    let mut views: Vec<(String, Point)> = Vec::new();
    if names.is_empty() {
        let mut largest: Vec<&Settled> = settlements.iter().collect();
        largest.sort_by(|a, b| b.read.cmp(&a.read).then_with(|| a.name.cmp(&b.name)));
        for (one, rank) in largest.into_iter().zip(1..=LARGEST) {
            if let Some(group) = plan.groups.get(one.group) {
                views.push((
                    format!("{} (by size {rank})", one.name),
                    middle_of(sites, group),
                ));
            }
        }
    }
    for name in names {
        match places.iter().find(|place| same_name(&place.name, name)) {
            Some(place) => views.push((
                place.name.clone(),
                (place.at.0 * horizontal, place.at.1 * horizontal),
            )),
            None => match position_of(name) {
                Some(at) => views.push((format!("at {} {}", at.0, at.1), at)),
                None => eprintln!("no place called {name} on this map"),
            },
        }
    }
    let mut villages: Vec<&Settled> = settlements
        .iter()
        .filter(|one| {
            plan.groups
                .get(one.group)
                .is_some_and(|group| group.kind == GroupKind::Village)
                && one.chosen >= VILLAGE_MOST
        })
        .collect();
    villages.sort_by(|a, b| {
        a.standing_pct
            .total_cmp(&b.standing_pct)
            .then_with(|| a.name.cmp(&b.name))
    });
    println!(
        "\nthe villages of at least {VILLAGE_MOST} chosen buildings, by the share that stands: {}",
        villages
            .iter()
            .map(|one| format!("{} {:.1} %", one.name, one.standing_pct))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (one, words) in [
        (villages.first(), "the worst village"),
        (villages.last(), "the best village"),
    ] {
        let Some(one) = one.filter(|_| villages.len() > 1) else {
            continue;
        };
        let Some(group) = plan.groups.get(one.group) else {
            continue;
        };
        views.push((format!("{} ({words})", one.name), middle_of(sites, group)));
    }
    for (name, centre) in &views {
        write_town(
            dir, name, *centre, plan, sites, built, around, project, index,
        )?;
    }
    Ok(())
}

/// The middle of `group` on the map: the mean of its buildings, in map metres. The node of the place in OpenStreetMap
/// is not used: it is often well aside of the houses that belong to it.
fn middle_of(sites: &[Site], group: &Group) -> Point {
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
}

/// Writes one picture of a town from above: the roads as built with their width, the water, the rails and the lots,
/// the houses that stand filled by the part that placed them with a mark at every entrance, and the buildings that do
/// not stand as outlines — those the choice left out in the colour of the reason, those it never took light and thin.
/// With a legend, a scale bar, north up and the scale of the map in the title.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "a developer tool: x and y of a picture, and every part of one drawing"
)]
fn write_town(
    dir: &Path,
    name: &str,
    centre: Point,
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    built: &BuildingsBuilt,
    around: &Surroundings,
    project: &Project,
    index: &BTreeMap<BuildingId, usize>,
) -> Result<()> {
    let half = TOWN_M / 2.0;
    let low = (centre.0 - half, centre.1 - half);
    let high = (centre.0 + half, centre.1 + half);
    let scale = f64::from(TOWN_PX) / TOWN_M;
    let x = |v: f64| (v - low.0) * scale;
    let y = |v: f64| (high.1 - v) * scale;
    let on = |p: Point| p.0 >= low.0 && p.0 <= high.0 && p.1 >= low.1 && p.1 <= high.1;
    let points = |corners: &[Point]| -> String {
        corners
            .iter()
            .map(|point| format!("{:.1},{:.1}", x(point.0), y(point.1)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let wide = TOWN_PX.saturating_add(LEGEND_PX);
    let mut svg = String::new();
    writeln!(svg, r#"<?xml version="1.0" encoding="UTF-8"?>"#)?;
    writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{wide}" height="{TOWN_PX}" viewBox="0 0 {wide} {TOWN_PX}">"#
    )?;
    writeln!(
        svg,
        r##"<rect width="{wide}" height="{TOWN_PX}" fill="#ffffff"/>"##
    )?;
    // the lots: a pale ground of their own
    for shape in around
        .kept
        .iter()
        .filter(|shape| shape.kind == KeepKind::Lot)
    {
        if let Outline::Ring { outer, .. } = &shape.outline
            && ring_comes_in(low, high, outer)
        {
            writeln!(
                svg,
                r#"<polygon points="{}" fill="{LOT_FILL}" fill-opacity="0.45" stroke="{LOT_FILL}" stroke-width="0.6"/>"#,
                points(outer)
            )?;
        }
    }
    // the water: the banks the build kept, as areas and as strips
    for shape in around
        .kept
        .iter()
        .filter(|shape| shape.kind == KeepKind::WaterBank)
    {
        match &shape.outline {
            Outline::Ring { outer, .. } if ring_comes_in(low, high, outer) => {
                writeln!(
                    svg,
                    r#"<polygon points="{}" fill="{WATER_FILL}"/>"#,
                    points(outer)
                )?;
            }
            Outline::Strip { line, half_m } => {
                if !polyline_comes_in(low, high, line) {
                    continue;
                }
                let mut path = String::new();
                for point in line {
                    let step = if path.is_empty() { "M" } else { "L" };
                    write!(path, "{step}{:.1} {:.1}", x(point.0), y(point.1))?;
                }
                let width = (2.0 * half_m * scale).max(1.0);
                writeln!(
                    svg,
                    r#"<path d="{path}" stroke="{WATER_FILL}" stroke-width="{width:.1}" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
                )?;
            }
            Outline::Ring { .. } => {}
        }
    }
    // the lines as built, each with its width: the rail bed, the paths, the small streets and the main roads
    let lines = |pick: &dyn Fn(&BuiltLine) -> bool,
                 colour: &str,
                 least: f64,
                 dash: &str|
     -> String {
        let mut out = String::new();
        for line in around.lines.iter().filter(|line| pick(line)) {
            let width = (2.0 * line.half_width_m * scale).max(least);
            for run in &line.built {
                let mut path = String::new();
                for point in run {
                    let step = if path.is_empty() { "M" } else { "L" };
                    let _ = write!(path, "{step}{:.1} {:.1}", x(point.0), y(point.1));
                }
                if !path.is_empty() {
                    let _ = writeln!(
                        out,
                        r#"<path d="{path}" stroke="{colour}" stroke-width="{width:.1}" fill="none" stroke-linecap="round" stroke-linejoin="round"{dash}/>"#
                    );
                }
            }
        }
        out
    };
    // the railway is dashed, so that it is told from a road of the same darkness
    svg.push_str(&lines(
        &|line| line.kind == MapKind::Rail,
        RAIL_LINE,
        1.8,
        r#" stroke-dasharray="9 5""#,
    ));
    svg.push_str(&lines(
        &|line| line.kind == MapKind::Path,
        PATH_ROAD,
        1.0,
        "",
    ));
    svg.push_str(&lines(
        &|line| line.kind == MapKind::Road && !line.main,
        SMALL_ROAD,
        1.4,
        "",
    ));
    svg.push_str(&lines(
        &|line| line.kind == MapKind::Road && line.main,
        MAIN_ROAD,
        2.0,
        "",
    ));
    // the houses that stand, filled by the part that placed them, with a mark at every entrance
    let standing: BTreeSet<BuildingId> = built.buildings.iter().map(|b| b.id).collect();
    let mut houses: BTreeMap<&'static str, usize> = BTreeMap::new();
    for building in &built.buildings {
        let Some(&i) = index.get(&building.id) else {
            continue;
        };
        let count = building.outline.len().max(1) as f64;
        let sum = building
            .outline
            .iter()
            .fold((0.0, 0.0), |(ax, ay), point| (ax + point.0, ay + point.1));
        if !on((sum.0 / count, sum.1 / count)) {
            continue;
        }
        let part = part_of(plan, i);
        let colour = match part {
            "point of interest" => MARK_COLOUR,
            "main beside a street" => MAIN_HOUSE_COLOUR,
            "outbuilding" => OUTBUILDING_COLOUR,
            _ => YARD_HOUSE_COLOUR,
        };
        *houses.entry(part).or_default() += 1;
        writeln!(
            svg,
            r##"<polygon points="{}" fill="{colour}" fill-opacity="0.9" stroke="#1a1a1a" stroke-width="0.4"/>"##,
            points(&building.outline)
        )?;
        for front in &building.fronts {
            // across the door and outside its wall, so that the mark is seen and no house is written over
            let across = (-front.along.1, front.along.0);
            let (from, to) = (
                (
                    front.centre.0 + front.along.0 * TICK_M / 2.0 - across.0 * TICK_M,
                    front.centre.1 + front.along.1 * TICK_M / 2.0 - across.1 * TICK_M,
                ),
                (
                    front.centre.0 + front.along.0 * TICK_M / 2.0 + across.0 * TICK_M,
                    front.centre.1 + front.along.1 * TICK_M / 2.0 + across.1 * TICK_M,
                ),
            );
            writeln!(
                svg,
                r##"<path d="M{:.1} {:.1}L{:.1} {:.1}" stroke="#111111" stroke-width="1.7"/>"##,
                x(from.0),
                y(from.1),
                x(to.0),
                y(to.1)
            )?;
        }
    }
    let mut left_out: BTreeMap<&'static str, usize> = BTreeMap::new();
    write_left_out(
        &mut svg,
        plan,
        sites,
        built,
        &standing,
        &on,
        &points,
        &mut left_out,
    )?;
    // the title, the legend, the scale bar and north
    let title = format!("{name}, 1:{:.0}", 1.0 / project.scale.horizontal);
    writeln!(
        svg,
        r##"<rect x="8" y="6" width="820" height="62" fill="#ffffff" fill-opacity="0.92"/>"##
    )?;
    writeln!(
        svg,
        r##"<text x="18" y="33" font-family="sans-serif" font-size="25" fill="#1a1a1a">{}</text>"##,
        escape(&title)
    )?;
    writeln!(
        svg,
        r##"<text x="18" y="57" font-family="sans-serif" font-size="16" fill="#4a4a4a">{TOWN_M:.0} map metres a side, roads as built with their width, houses filled by the part that placed them</text>"##
    )?;
    let legend: Vec<(&str, bool, String)> = vec![
        (
            MAIN_HOUSE_COLOUR,
            true,
            format!(
                "main house beside a street: {}",
                houses.get("main beside a street").copied().unwrap_or(0)
            ),
        ),
        (
            YARD_HOUSE_COLOUR,
            true,
            format!(
                "main house of a farm, a hamlet or a yard: {}",
                houses.get("main in a yard").copied().unwrap_or(0)
            ),
        ),
        (
            MARK_COLOUR,
            true,
            format!(
                "point of interest: {}",
                houses.get("point of interest").copied().unwrap_or(0)
            ),
        ),
        (
            OUTBUILDING_COLOUR,
            true,
            format!(
                "outbuilding: {}",
                houses.get("outbuilding").copied().unwrap_or(0)
            ),
        ),
        (
            NO_ROOM_LINE,
            false,
            format!(
                "dropped after it was chosen, no room: {}",
                left_out
                    .get("dropped after it was chosen: no room")
                    .copied()
                    .unwrap_or(0)
            ),
        ),
        (
            NO_HEIGHT_LINE,
            false,
            format!(
                "dropped after it was chosen, no ground: {}",
                left_out
                    .get("dropped after it was chosen: no ground")
                    .copied()
                    .unwrap_or(0)
            ),
        ),
        (
            DENSITY_LINE,
            false,
            format!(
                "left out for the density: {}",
                left_out
                    .get("left out for the density")
                    .copied()
                    .unwrap_or(0)
            ),
        ),
    ];
    // the legend stands in a band right of the map, so that it hides nothing of the place
    let left = TOWN_PX.saturating_add(8);
    writeln!(
        svg,
        r##"<rect x="{left}" y="6" width="{}" height="{}" fill="#ffffff" stroke="#bbbbbb"/>"##,
        LEGEND_PX.saturating_sub(16),
        TOWN_PX.saturating_sub(12)
    )?;
    writeln!(
        svg,
        r##"<text x="{}" y="34" font-family="sans-serif" font-size="14" fill="#4a4a4a">a short black tick across the door of every entrance;</text>"##,
        left + 12
    )?;
    writeln!(
        svg,
        r##"<text x="{}" y="54" font-family="sans-serif" font-size="14" fill="#4a4a4a">the railway is the dashed line</text>"##,
        left + 12
    )?;
    for (row, (colour, filled, words)) in legend.iter().enumerate() {
        let at = 86 + 26 * u32::try_from(row).unwrap_or_default();
        if *filled {
            writeln!(
                svg,
                r##"<rect x="{}" y="{}" width="18" height="14" fill="{colour}" stroke="#1a1a1a" stroke-width="0.4"/>"##,
                left + 12,
                at.saturating_sub(12)
            )?;
        } else {
            writeln!(
                svg,
                r#"<rect x="{}" y="{}" width="18" height="14" fill="none" stroke="{colour}" stroke-width="1.6"/>"#,
                left + 12,
                at.saturating_sub(12)
            )?;
        }
        writeln!(
            svg,
            r##"<text x="{}" y="{at}" font-family="sans-serif" font-size="15" fill="#1a1a1a">{}</text>"##,
            left + 38,
            escape(words)
        )?;
    }
    let bar = 100.0 * scale;
    let (right, bottom) = (TOWN_PX.saturating_sub(40), TOWN_PX.saturating_sub(30));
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
    // north, up
    let (arrow, tip) = (TOWN_PX.saturating_sub(60), TOWN_PX.saturating_sub(140));
    writeln!(
        svg,
        r##"<path d="M{arrow} {tip}l14 34l-14 -10l-14 10z" fill="#1a1a1a"/>"##
    )?;
    writeln!(
        svg,
        r##"<text x="{}" y="{}" font-family="sans-serif" font-size="18" fill="#1a1a1a">N</text>"##,
        arrow.saturating_sub(7),
        tip.saturating_sub(6)
    )?;
    writeln!(svg, "</svg>")?;
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let file = dir.join(format!("town-{safe}.svg"));
    std::fs::write(&file, svg)?;
    println!("picture: {}", file.display());
    convert(&file, wide);
    Ok(())
}

#[cfg(test)]
mod tests {
    use naves_core::surround::KeptShape;

    use super::*;

    #[test]
    fn only_what_the_user_put_keeps_the_ground_before_a_door_free() {
        let id: ObjectId = "road/1:1-5/4".parse().expect("an object id");
        let object = |id: Option<ObjectId>, model: &str| PlacedObject {
            id,
            model: model.to_string(),
            x: 0.0,
            y: 0.0,
            yaw: 0.0,
            scale: 1.0,
        };
        let model = "DZ/roads/road.p3d";
        let replaced = BTreeMap::from([(&id, model)]);
        // a model the user placed stands on no generated object, so it is one of the user's
        assert!(by_the_user(&object(None, model), &replaced));
        // a generated object the user did not touch is none, and it keeps no ground free in front of a door
        assert!(!by_the_user(
            &object(Some(id.clone()), "DZ/tracks/track.p3d"),
            &replaced
        ));
        // one an edit gave another model is the user's
        assert!(by_the_user(&object(Some(id.clone()), model), &replaced));
    }

    #[test]
    fn a_shape_that_crosses_the_picture_is_drawn_in_it() {
        let (low, high) = ((0.0, 0.0), (100.0, 100.0));
        // a river from the west to the east, both of its ends outside the picture
        assert!(line_comes_in(low, high, (-50.0, 50.0), (150.0, 50.0)));
        // one across a corner
        assert!(line_comes_in(low, high, (-50.0, -50.0), (150.0, 150.0)));
        // one that passes beside the picture stays out, and one wholly inside is in it
        assert!(!line_comes_in(low, high, (-50.0, 150.0), (150.0, 150.0)));
        assert!(line_comes_in(low, high, (10.0, 10.0), (20.0, 20.0)));
        // a lake around the whole picture is in it, although no corner of it is
        let held = [
            (-50.0, -50.0),
            (150.0, -50.0),
            (150.0, 150.0),
            (-50.0, 150.0),
        ];
        assert!(ring_comes_in(low, high, &held));
        // one beside the picture is not, and a lot crossing it is, without a corner inside
        let beside = [(150.0, 0.0), (200.0, 0.0), (200.0, 20.0), (150.0, 20.0)];
        assert!(!ring_comes_in(low, high, &beside));
        let across = [(-50.0, 10.0), (150.0, 10.0), (150.0, 30.0), (-50.0, 30.0)];
        assert!(ring_comes_in(low, high, &across));
        // a strip of water along the picture is in it, one beside it is not
        assert!(polyline_comes_in(
            low,
            high,
            &[(-10.0, 20.0), (110.0, 20.0), (110.0, 40.0)]
        ));
        assert!(!polyline_comes_in(
            low,
            high,
            &[(-10.0, -20.0), (110.0, -20.0)]
        ));
    }

    /// The dead end `way` of 50 m to the north from a road along y = 1000, as planned, and `built` of it, with a
    /// building 8 m beyond its end as planned.
    fn a_dead_end(way: ElementId, built: Vec<Vec<Point>>) -> (RoadGraph, Vec<Site>, Surroundings) {
        let ways: [(i64, Vec<i64>, Vec<Point>); 2] = [
            (
                1,
                vec![1, 2, 3],
                vec![(900.0, 1000.0), (1000.0, 1000.0), (1100.0, 1000.0)],
            ),
            (
                way.raw().expect("an id"),
                vec![2, 4],
                vec![(1000.0, 1000.0), (1000.0, 1050.0)],
            ),
        ];
        let tags = BTreeMap::from([("highway".to_string(), "residential".to_string())]);
        let features: Vec<Feature> = (ways.iter())
            .map(|(way, nodes, points)| Feature {
                id: match ElementId::from_raw(*way) {
                    Some(ElementId::User(n)) => format!("user/way/{n}/0"),
                    _ => format!("osm/way/{way}/0"),
                },
                way_id: *way,
                source: naves_core::features::Source::Osm,
                kind: naves_core::features::classify(&tags).expect("a road"),
                points: points.clone(),
                nodes: nodes.clone(),
            })
            .collect();
        let line = |n: usize, built: Vec<Vec<Point>>| BuiltLine {
            id: features[n].id.clone(),
            kind: MapKind::Road,
            // the clean-up of the roads moved them 4 m, so that the plan does not run on them
            original: (features[n].points.iter())
                .map(|p| (p.0 + 4.0, p.1))
                .collect(),
            built,
            half_width_m: 3.5,
            unpaved: false,
            main: false,
        };
        let around = Surroundings {
            lines: vec![line(0, vec![features[0].points.clone()]), line(1, built)],
            ..Surroundings::default()
        };
        let site = Site {
            id: BuildingId::Way(9),
            rect: house_around((1000.0, 1062.0)),
            long_m: 10.0,
            area_m2: 80.0,
            tags: BTreeMap::new(),
            around: None,
            farmyard: None,
            setting: naves_core::buildings::Setting::default(),
            inside: Vec::new(),
        };
        (build_graph(&features), vec![site], around)
    }

    /// The rectangle of a house of 10 by 8 m around `centre`.
    fn house_around(centre: Point) -> Rect {
        Rect {
            centre,
            along: (1.0, 0.0),
            half: (5.0, 4.0),
        }
    }

    #[test]
    fn a_dead_end_is_empty_by_its_end_as_built() {
        let scale = Scale {
            horizontal: 1.0,
            height: 1.0,
        };
        let empty = |built: Vec<Vec<Point>>, house: Point| {
            let (graph, sites, around) = a_dead_end(ElementId::Osm(2), built);
            let rects = [(BuildingId::Way(9), house_around(house))];
            empty_dead_ends(&graph, &sites, &rects, &around, &scale, 2048.0)
        };
        let planned = vec![vec![(1000.0, 1000.0), (1000.0, 1050.0)]];
        let id = BuildingId::Way(9);
        assert_eq!(empty(planned.clone(), (1000.0, 1062.0)), (1, Vec::new()));
        assert_eq!(
            empty(planned, (1000.0, 1100.0)),
            (1, vec![((1000.0, 1050.0), id)])
        );
        // built 12 m to the east: the building stands by that end, and not by the one of the plan
        let moved = vec![vec![(1012.0, 1000.0), (1012.0, 1050.0)]];
        assert_eq!(empty(moved.clone(), (1032.0, 1062.0)), (1, Vec::new()));
        assert_eq!(
            empty(moved, (980.0, 1062.0)),
            (1, vec![((1012.0, 1050.0), id)])
        );
        // nothing was built of it, or only its first metres: there is no dead end to a building
        assert_eq!(empty(Vec::new(), (1000.0, 1100.0)), (0, Vec::new()));
        let start = vec![vec![(1000.0, 1000.0), (1000.0, 1010.0)]];
        assert_eq!(empty(start, (1000.0, 1100.0)), (0, Vec::new()));
    }

    #[test]
    fn a_dead_end_the_user_drew_counts_as_any_other() {
        let scale = Scale {
            horizontal: 1.0,
            height: 1.0,
        };
        let built = vec![vec![(1000.0, 1000.0), (1000.0, 1050.0)]];
        let (graph, sites, around) = a_dead_end(ElementId::User(2), built);
        assert_eq!(
            empty_dead_ends(&graph, &sites, &[], &around, &scale, 2048.0),
            (1, vec![((1000.0, 1050.0), BuildingId::Way(9))])
        );
    }

    #[test]
    fn a_building_is_found_by_its_walls_and_not_by_its_middle() {
        let room = Rect {
            centre: (85.0, 20.0),
            along: (1.0, 0.0),
            half: (10.0, 4.0),
        };
        // its middle is two cells of 40 m away from the question, its west wall only 36 m
        let homes = Homes::new(&[(3, room)]);
        assert_eq!(homes.near((39.0, 20.0)), Some(3));
        // and one whose walls are out of reach is none
        let far = Rect {
            centre: (200.0, 20.0),
            ..room
        };
        let homes = Homes::new(&[(3, far)]);
        assert_eq!(homes.near((39.0, 20.0)), None);
    }

    #[test]
    fn a_cut_stretch_reports_the_metres_it_loses() {
        let length = 100.0;
        assert!((changed_m(length, &Extent::Remove) - 100.0).abs() < 1e-9);
        // a 100 m stretch cut to the first 30 m loses the 70 m behind them
        let head = Extent::Cut {
            from_m: 0.0,
            to_m: 30.0,
        };
        assert!((changed_m(length, &head) - 70.0).abs() < 1e-9);
        // a piece out of the middle loses both ends
        let middle = Extent::Cut {
            from_m: 10.0,
            to_m: 90.0,
        };
        assert!((changed_m(length, &middle) - 20.0).abs() < 1e-9);
        // a part that holds more than the stretch is no loss of its own
        let beyond = Extent::Cut {
            from_m: -10.0,
            to_m: 120.0,
        };
        assert!((changed_m(length, &beyond) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn a_wall_is_measured_to_the_edge_of_the_street_in_real_metres() {
        let room = Rect {
            centre: (0.0, 0.0),
            along: (1.0, 0.0),
            half: (4.0, 3.0),
        };
        // the centre line 50 real metres east of the middle of the house, 3.5 map metres to each side
        let at_1_to_1 = wall_to_street_edge(&room, (50.0, 0.0), 3.5, 1.0);
        assert!((at_1_to_1 - 42.5).abs() < 1e-9, "{at_1_to_1}");
        // on a map at 1:2 the same half width is 7 real metres, so a wall 46 real metres off the line is 39 from it
        let at_1_to_2 = wall_to_street_edge(&room, (25.0, 0.0), 3.5, 0.5);
        assert!((at_1_to_2 - 39.0).abs() < 1e-9, "{at_1_to_2}");
    }

    #[test]
    fn a_house_is_over_a_road_by_the_width_of_the_road_beside_it() {
        // a street 3 m to each side with a junction of 6 m at its end, and a bridge, which keeps no strip
        let strip = |line: Vec<Point>, half_m: f64| KeptShape {
            kind: KeepKind::Road,
            outline: Outline::Strip { line, half_m },
            trees_m: 0.0,
            bushes_m: 0.0,
            crown_air_m: None,
            way: None,
        };
        let line = |id: &str, run: Vec<Point>| BuiltLine {
            id: id.to_string(),
            kind: MapKind::Road,
            original: run.clone(),
            built: vec![run],
            half_width_m: 6.0,
            unpaved: false,
            main: false,
        };
        let around = Surroundings {
            lines: vec![
                line("street", vec![(0.0, 0.0), (50.0, 0.0), (60.0, 0.0)]),
                line("bridge", vec![(0.0, 100.0), (50.0, 100.0)]),
            ],
            kept: vec![
                strip(vec![(0.0, 0.0), (50.0, 0.0)], 3.0),
                strip(vec![(50.0, 0.0), (60.0, 0.0)], 6.0),
            ],
            ..Surroundings::default()
        };
        let house = |n: i64, centre: Point| {
            let rect = Rect {
                centre,
                along: (1.0, 0.0),
                half: (4.0, 4.0),
            };
            (BuildingId::Way(n), rect)
        };
        let over = over_roads(
            &[
                house(1, (20.0, 9.0)),
                house(2, (20.0, -6.0)),
                house(3, (20.0, 109.0)),
            ],
            &around,
        );
        let ids: Vec<BuildingId> = over.iter().map(|(id, ..)| *id).collect();
        assert_eq!(ids, [BuildingId::Way(2), BuildingId::Way(3)]);
    }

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

    /// A rectangle 20 by 8 m whose long side runs east, with its middle at the origin.
    const WALL: Rect = Rect {
        centre: (0.0, 0.0),
        along: (1.0, 0.0),
        half: (10.0, 4.0),
    };

    #[test]
    fn a_wall_is_square_to_the_street_within_ten_degrees() {
        let east = (1.0, 0.0);
        assert!(square_to(&WALL, east, SQUARE_DEG));
        // 10 degrees off is still square, 11 is not
        let skew = |degrees: f64| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            (cos, sin)
        };
        assert!(square_to(&WALL, skew(9.9), SQUARE_DEG));
        assert!(!square_to(&WALL, skew(10.1), SQUARE_DEG));
        // a street that runs north is as square to this house as one that runs east: its walls are both
        assert!(square_to(&WALL, (0.0, 1.0), SQUARE_DEG));
        // a street at 45 degrees is square to neither wall
        assert!(!square_to(&WALL, skew(45.0), SQUARE_DEG));
        // a street that runs the other way is the same street
        assert!(square_to(&WALL, (-1.0, 0.0), SQUARE_DEG));
        assert!((angle_between((1.0, 0.0), (0.0, 1.0)) - 90.0).abs() < 1e-9);
        assert!((angle_between((1.0, 0.0), (2.0, 0.0))).abs() < 1e-9);
        // a direction without one is square to nothing
        assert!(!square_to(&WALL, (0.0, 0.0), SQUARE_DEG));
    }

    #[test]
    fn the_distance_of_a_house_to_its_street() {
        // the street runs east 6 m south of the wall of the house
        let runs: Vec<&[Point]> = vec![&[(-100.0, -10.0), (100.0, -10.0)]];
        let near = street_near(&WALL, &runs).expect("a street");
        assert!((near.away_m - 6.0).abs() < 1e-9, "{:?}", near.away_m);
        assert!((near.along.0 - 1.0).abs() < 1e-9 && near.along.1.abs() < 1e-9);
        assert!((near.at.1 + 10.0).abs() < 1e-9);
        // a street that runs through the house is at no distance at all
        let through: Vec<&[Point]> = vec![&[(-100.0, 0.0), (100.0, 0.0)]];
        assert!(street_near(&WALL, &through).expect("a street").away_m.abs() < 1e-9);
        // one that ends beside it keeps its corner's distance
        let ending: Vec<&[Point]> = vec![&[(-50.0, -10.0), (0.0, -10.0)]];
        assert!((street_near(&WALL, &ending).expect("a street").away_m - 6.0).abs() < 1e-9);
        // turned a quarter the long side runs north, so the street south of it is 4 m from its short side
        let quarter = Rect {
            along: (0.0, 1.0),
            ..WALL
        };
        let beside: Vec<&[Point]> = vec![&[(-100.0, -14.0), (100.0, -14.0)]];
        assert!((street_near(&quarter, &beside).expect("a street").away_m - 4.0).abs() < 1e-9);
        // no street at all
        assert!(street_near(&WALL, &[]).is_none());
    }

    #[test]
    fn a_house_with_its_door_away_from_the_street_turns_its_back_to_it() {
        // the street lies to the south of the house, so the wall that faces it is the south one
        let towards = (0.0, -1.0);
        let front = |out: Point| Rect {
            centre: (out.0 * 5.0, out.1 * 4.0),
            along: out,
            half: (2.0, 1.0),
        };
        let south = front((0.0, -1.0));
        let north = front((0.0, 1.0));
        let east = front((1.0, 0.0));
        // a door in the wall towards the street, or in a side wall: no back
        assert!(!back_to(&[south], &WALL, towards));
        assert!(!back_to(&[east], &WALL, towards));
        assert!(!back_to(&[north, south], &WALL, towards));
        // its only door in the wall away from the street: its back
        assert!(back_to(&[north], &WALL, towards));
        // no door at all: no back either
        assert!(!back_to(&[], &WALL, towards));
        // and the walls are told apart as the house stands turned
        let quarter = Rect {
            along: (0.0, 1.0),
            ..WALL
        };
        let door = |out: Point| Rect {
            centre: (out.0 * 4.0, out.1 * 5.0),
            along: out,
            half: (2.0, 1.0),
        };
        assert!(!back_to(&[door((0.0, -1.0))], &quarter, towards));
        assert!(back_to(&[door((0.0, 1.0))], &quarter, towards));
    }

    #[test]
    fn a_position_is_two_finite_numbers() {
        assert_eq!(position_of("1512.5, 6576"), Some((1512.5, 6576.0)));
        for words in ["NaN,200", "1e309,200", "200,-inf", "200", "Berg,Tal"] {
            assert_eq!(position_of(words), None, "{words}");
        }
    }

    #[test]
    fn a_place_is_found_by_its_name_however_it_is_spelled() {
        assert!(same_name("Schönau am Königssee", "Schoenau am Koenigssee"));
        assert!(same_name("Schönau am Königssee", "schoenau am koenigssee"));
        assert!(same_name("Berchtesgaden", "Berchtesgaden"));
        assert!(!same_name("Berchtesgaden", "Bischofswiesen"));
        assert!(same_name("Königssee-Süd", "Koenigssee Süd"));
    }

    #[test]
    fn a_figure_says_ok_or_misses_where_its_goal_is() {
        let half = Figure::at_least("x", 4, 5, 80.0);
        assert_eq!(half.met, Some(true));
        assert_eq!(half.value, "4 of 5 = 80 %");
        let under = Figure::at_least("x", 3, 5, 80.0);
        assert_eq!(under.met, Some(false));
        // nothing to count is no "ok": there is nothing that met the goal
        assert_eq!(Figure::at_least("x", 0, 0, 80.0).met, Some(false));
        assert_eq!(Figure::none_of("x", 0).met, Some(true));
        assert_eq!(Figure::none_of("x", 2).met, Some(false));
        assert_eq!(Figure::at_most_s("x", 19.9, 20.0).met, Some(true));
        assert_eq!(Figure::at_most_s("x", 20.4, 20.0).met, Some(false));
        assert_eq!(Figure::plain("x", "y").met, None);
    }

    #[test]
    fn a_pair_parts_at_a_distance_below_its_own() {
        let group = Group {
            kind: GroupKind::Farm,
            members: vec![0, 1],
        };
        let pairs = [
            (3.0, &group, "a", "b"),
            (5.0, &group, "c", "d"),
            (7.0, &group, "e", "f"),
        ];
        // just below the largest distance of the three, only the pair that stands that far apart parts
        let parted = parting(&pairs, 6.9);
        assert_eq!(parted.len(), 1, "{parted:?}");
        assert_eq!(parted.first().map(|(was, ..)| *was), Some(7.0));
        // above every one of them nothing parts, and below every one of them all do
        assert!(parting(&pairs, 7.1).is_empty());
        assert_eq!(parting(&pairs, 2.9).len(), 3);
    }
}
