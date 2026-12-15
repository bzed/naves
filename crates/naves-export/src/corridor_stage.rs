// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor step: the lines of the build that run side by side, and the room they make for each other (spec 5).
//!
//! [`members`] turns the road graph, the railways and the water lines of a build into the members the corridor step measures
//! and moves; [`run`] is the step itself: it holds what may not move (a bridge, a tunnel, a level crossing, a lot's street,
//! a roundabout, an end at the map's edge, a `naves:keep=yes` way), measures what the members lack of each other, solves
//! every group of them alone and puts the moved lines back into the graph and the railways.
//!
//! **Rails are held** in this step (spec 5.3, the first pass): the roads beside a track give way, and the track stays the
//! line the plain fit took. The second pass, which frees the railway of a group as a whole, is judged by what the fit makes
//! of the moved line (ruling R53, per group) and is kept only when that fit has no new gap or kink: it therefore belongs to
//! the task that fits the track on the moved lines (plan Task 12), and until then every group is solved with the rails held.
//!
//! A build in which no two members are neighbours has no group: nothing is measured, nothing moves, and the graph and the
//! railways come back as they were. What the step did reaches `report.json` as the section `corridor` ([`CorridorReport`]);
//! what later stages read of it ([`CorridorCarry`]) does not.

use std::collections::BTreeMap;

use naves_core::catalog::PieceCatalog;
use naves_core::corridor::{
    Cause, Channel, CorridorError, Dropped, Ground, Hold, Kind, Member, Params, Pt, Run, Solution,
    WaterClass, conflicts, solve,
};
use naves_core::features::{WaterKind, WaterLine};
use naves_core::heightmap::Heightmap;
use naves_core::netclean::lot::LotGroup;
use naves_core::rail::{RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M};
use naves_core::railclear::{STEP_M, distance_to};
use naves_core::reroute::{PLAN_BRIDGE_HOLD_M, PLAN_CROSSING_END_M};
use naves_core::roadnet::{
    NO_NODE, Rails, RoadGraph, Stretch, join_rails, over_crossings, rings, road_rail_crossings,
};
use rayon::prelude::*;

/// What the corridor step needs of the build that the graph does not carry (spec 5.2): the lots' groups, whose streets
/// stay where they are drawn, and the map's edge, where an end may not move.
pub struct Holds<'a> {
    /// The lots' groups ([`naves_core::netclean::lot::groups`]): a stretch inside one of a group's lots is held, with the
    /// id of that lot as the cause's `by`.
    pub lots: &'a [LotGroup],
    /// The map's extent in map metres: its least (x, y) and its greatest.
    pub map_m: (Pt, Pt),
    /// Whether a waterway may be moved at all: it is `false` until the water stage exists (spec 8), and then a water member
    /// is measured but never moved.
    pub water_free: bool,
}

/// What the corridor step hands to the stages after it: the fit of the railway on the moved lines (plan Task 12) and the
/// moved water lines (plan Task 18). Neither is written down — only [`CorridorReport`] reaches `report.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CorridorCarry {
    /// The railway fitted on the moved lines; `None` until the task that fits it exists.
    pub rail_fit: Option<RailFit>,
    /// The water lines as the step moved them; empty until the water stage exists.
    pub water_lines: Vec<WaterLine>,
}

/// The fit of the railway on the lines the corridor step moved (plan Task 12). Empty until that task makes it: nothing of
/// it is guessed here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RailFit;

/// A member that the corridor step moved (spec 5.5): a move is not a finding, so every moved member is listed.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// What moved.
    pub kind: Kind,
    /// Its id.
    pub id: String,
    /// The furthest any sample of its line was moved, in metres.
    pub furthest_m: f64,
    /// How much of its line was moved, in metres.
    pub length_m: f64,
}

/// What the corridor step made of a build (spec 5.5): where the members were short of each other before it and after, what
/// it moved and what it dropped. The ids name the members in the order of the build, then the obstacles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CorridorReport {
    /// Where the members and the obstacles were short of each other before the step (spec 5.2).
    pub before: Vec<Run>,
    /// Where they still are after it (spec 5.5).
    pub after: Vec<Run>,
    /// The members whose lines moved, in the order of the build.
    pub moved: Vec<Moved>,
    /// The minor roads the step cut out (spec 5.5); empty until the dropping exists (plan Task 15).
    pub dropped: Vec<Dropped>,
    /// The members in the order of the build, then the obstacles: what a [`Run`]'s indices name.
    pub ids: Vec<(Kind, String)>,
}

impl CorridorReport {
    /// Whether the step had anything to do, and so whether the build writes the section `corridor` at all: a build in which
    /// no two members are neighbours has neither a run nor a move, and the `report.json` it had before.
    #[must_use]
    pub fn touched(&self) -> bool {
        !(self.before.is_empty()
            && self.after.is_empty()
            && self.moved.is_empty()
            && self.dropped.is_empty())
    }

    /// The section `corridor` of `build/report.json`, with the ids of every member a run names.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        let name = |i: usize| -> serde_json::Value {
            self.ids.get(i).map_or(
                serde_json::Value::Null,
                |(kind, id)| serde_json::json!({ "kind": kind_name_of(*kind), "id": id }),
            )
        };
        let runs = |runs: &[Run]| -> Vec<serde_json::Value> {
            runs.iter()
                .map(|run| {
                    serde_json::json!({
                        "a": name(run.a),
                        "b": name(run.b),
                        "x": run.at.0,
                        "y": run.at.1,
                        "gap_m": run.gap_m,
                        "short_m": run.short_m,
                        "length_m": run.length_m,
                        "summed_m2": run.summed_m2,
                    })
                })
                .collect()
        };
        serde_json::json!({
            "before": runs(&self.before),
            "after": runs(&self.after),
            "moved": self
                .moved
                .iter()
                .map(|moved| serde_json::json!({
                    "kind": kind_name_of(moved.kind),
                    "id": moved.id,
                    "furthest_m": moved.furthest_m,
                    "length_m": moved.length_m,
                }))
                .collect::<Vec<_>>(),
            "dropped": self
                .dropped
                .iter()
                .map(|dropped| serde_json::json!({
                    "id": dropped.id,
                    "beside": dropped.beside,
                    "from_m": dropped.from,
                    "to_m": dropped.to,
                    "length_m": dropped.length_m,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

/// The name of a [`Kind`]: `road`, `rail` or `water`, for the lines of a report and for a warning.
#[must_use]
pub fn kind_name_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Road => "road",
        Kind::Rail => "rail",
        Kind::Water => "water",
    }
}

/// How much of `was` moved, in metres: the length of its line whose samples the step left further than a centimetre from
/// the line it made of them.
fn moved_length_m(was: &[Pt], now: &[Pt]) -> f64 {
    let mut length = 0.0;
    for sample in samples_of(was) {
        if distance_to(sample, now).is_some_and(|d| d > MOVE_M) {
            length += STEP_M;
        }
    }
    length
}

/// `line` as the samples the corridor step walks it in, one every [`STEP_M`] metres: the points it has where they are that
/// close together, and the points in between where they are not.
fn samples_of(line: &[Pt]) -> Vec<Pt> {
    let mut out = Vec::new();
    let mut push = |p: Pt| {
        if out.last().copied() != Some(p) {
            out.push(p);
        }
    };
    for pair in line.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.last()) else {
            continue;
        };
        push(a);
        let length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        let count = (length / STEP_M).ceil();
        if !count.is_finite() || count < 1.0 {
            continue;
        }
        let mut k = 1.0;
        while k < count {
            let t = k / count;
            push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
            k += 1.0;
        }
    }
    if let Some(&last) = line.last() {
        push(last);
    }
    out
}

/// The length of `line` along its points, in metres.
fn line_length_m(line: &[Pt]) -> f64 {
    line.windows(2)
        .map(|pair| match (pair.first(), pair.last()) {
            (Some(a), Some(b)) => ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt(),
            _ => 0.0,
        })
        .sum()
}

/// A move below this, in metres, is no move: the member keeps its line (the tolerance the corridor's measurement works to).
const MOVE_M: f64 = 0.01;

/// The members of a build: its railways, then its roads, then its waterways, each in the order of the build. A run is
/// measured along its lower-indexed member, and spec 9 counts metres of track: so the railways come first.
///
/// A road is as wide as its family ([`naves_core::catalog::Family::width_m`]) and as tight in its bends as the catalog's
/// tightest arc for it; a railway's bed is [`RAIL_BED_SINGLE_M`] wide, or [`RAIL_BED_DOUBLE_M`] where `tracks` says the
/// stretch carries two, and it bends as tight as its own set's arc. A waterway's channel is [`Channel::of`] with its class and
/// the raw `width` tag of the way — never [`WaterLine::width`], whose 2, 6 and 10 m defaults are not the channel's (spec 4.3).
///
/// A way whose line leaves the map and comes back is several water lines, and they are named `<way>#<n>` for the n-th of them
/// in order: one id each, so that a report can tell them apart.
///
/// `water_free` says whether the water may be moved at all: it is `false` until the water stage exists (spec 8), and then a
/// water member is measured but never moved.
#[must_use]
pub fn members(
    graph: &RoadGraph,
    rails: &Rails,
    water: &[WaterLine],
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&Stretch) -> u8,
    water_free: bool,
) -> Vec<Member> {
    let mut out: Vec<Member> =
        Vec::with_capacity(graph.stretches.len() + rails.stretches.len() + water.len());
    let mut roads: Vec<Member> = Vec::with_capacity(graph.stretches.len());
    for stretch in &graph.stretches {
        let min_radius_m = catalog
            .tightest_arc(stretch.family)
            .unwrap_or(f64::INFINITY);
        roads.push(Member::road(
            &stretch.id,
            stretch.points.clone(),
            [stretch.start, stretch.end],
            stretch.family.width_m(),
            min_radius_m,
        ));
    }
    for stretch in &rails.stretches {
        // an abandoned line asks for no room and a tunnel is under the ground: neither bends with the corridor
        if stretch.path || stretch.tunnel || !stretch.family.is_rail() {
            continue;
        }
        let bed_m = if tracks(stretch) >= 2 {
            RAIL_BED_DOUBLE_M
        } else {
            RAIL_BED_SINGLE_M
        };
        let min_radius_m = naves_core::railwiden::min_rail_radius(catalog, stretch.family)
            .or_else(|| catalog.tightest_arc(stretch.family))
            .unwrap_or(f64::INFINITY);
        out.push(Member::rail(
            &stretch.id,
            stretch.points.clone(),
            [stretch.start, stretch.end],
            bed_m,
            min_radius_m,
        ));
    }
    let mut pieces: BTreeMap<i64, usize> = BTreeMap::new();
    out.extend(roads);
    for line in water {
        let class = class_of(line);
        let n = pieces.entry(line.way).or_insert(0);
        let id = format!("{}#{n}", line.way);
        *n += 1;
        let mut member = Member::water(
            &id,
            line.points.clone(),
            [naves_core::roadnet::NO_NODE; 2],
            Channel::of(class, line.width_m),
            class,
        );
        member.free = water_free;
        out.push(member);
    }
    out
}

/// The cross-section class of a water line (spec 4.3): a river and a canal are a river, a stream is a stream unless it is
/// marked `intermittent`, and a ditch, a drain and an intermittent stream are a creek.
#[must_use]
pub fn class_of(line: &WaterLine) -> WaterClass {
    match line.kind {
        WaterKind::River | WaterKind::Canal => WaterClass::River,
        WaterKind::Stream if line.intermittent => WaterClass::Creek,
        WaterKind::Stream => WaterClass::Stream,
        WaterKind::Ditch | WaterKind::Drain => WaterClass::Creek,
    }
}

/// What a member of the build is: `road`, `rail` or `water`, for the lines of a report.
#[must_use]
pub fn kind_name(member: &Member) -> &'static str {
    kind_name_of(member.kind)
}

/// The corridor step of one build (spec 5): the members of `built`, `rails` and `water`, the holds of `held` set on them, the
/// groups of neighbours solved one by one and the moved lines put back into the graph and the railways.
///
/// A group is a set of members that are neighbours (spec 5.2, [`naves_core::corridor::neighbours`]) or that share an
/// OpenStreetMap node they may move. Each group is solved on its own in the pool the build already runs in, and the results
/// are collected in the order of the groups, so the same map gives the same bytes for any number of threads.
///
/// The nodes that moved go into every stretch that ends at them — the members' arms and the stretches that are no members —
/// and into [`Rails::shared`], so that no junction of the moved network is left open. The rails stay held (see the module
/// doc).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "the step in the order it takes: holds, measure, groups, solve, put back, measure"
)]
pub fn run(
    built: &RoadGraph,
    rails: &Rails,
    water: &[WaterLine],
    catalog: &PieceCatalog,
    base: &Heightmap,
    held: &Holds<'_>,
    tracks: &dyn Fn(&Stretch) -> u8,
) -> (RoadGraph, Rails, CorridorReport, CorridorCarry) {
    let mut group_members = members(built, rails, water, catalog, tracks, held.water_free);
    hold_members(&mut group_members, built, rails, held);
    let report_ids: Vec<(Kind, String)> = group_members
        .iter()
        .map(|member| (member.kind, member.id.clone()))
        .collect();
    if group_members.len() < 2 {
        return (
            built.clone(),
            rails.clone(),
            CorridorReport {
                ids: report_ids,
                ..CorridorReport::default()
            },
            CorridorCarry::default(),
        );
    }
    let ground = |p: Pt| f64::from(base.sample(p.0, p.1).height);
    let ground = Ground(&ground);
    let before = conflicts(&group_members, &[], Some(&ground));
    let groups = groups_of(&group_members);
    if groups.is_empty() {
        return (
            built.clone(),
            rails.clone(),
            CorridorReport {
                ids: report_ids,
                ..CorridorReport::default()
            },
            CorridorCarry::default(),
        );
    }
    let solved: Vec<Result<Solution, CorridorError>> = groups
        .par_iter()
        .map(|group| {
            let lines: Vec<Member> = group
                .iter()
                .filter_map(|&i| group_members.get(i).cloned())
                .collect();
            solve(&lines, &[], Some(&ground), Params::FIRST)
        })
        .collect();
    // the moved line of every member, by id, and what moved it so that a report can say so
    let mut moved_lines: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    let mut moved: Vec<Moved> = Vec::new();
    let mut nodes: BTreeMap<i64, Pt> = BTreeMap::new();
    for (group, solution) in groups.iter().zip(&solved) {
        // a group whose program has no solution keeps its lines: the room it lacks is reported, not made
        let Ok(solution) = solution else {
            continue;
        };
        let mut group_moved: Vec<(usize, Moved)> = Vec::new();
        for ((&index, line), &furthest_m) in
            group.iter().zip(&solution.lines).zip(&solution.moved_m)
        {
            let Some(member) = group_members.get(index) else {
                continue;
            };
            if furthest_m <= MOVE_M {
                continue;
            }
            group_moved.push((
                index,
                Moved {
                    kind: member.kind,
                    id: member.id.clone(),
                    furthest_m,
                    length_m: moved_length_m(&member.line, line),
                },
            ));
            moved_lines.insert(member.id.clone(), line.clone());
        }
        for (index, entry) in group_moved {
            if let Some(member) = group_members.get_mut(index)
                && let Some(line) = moved_lines.get(&member.id)
            {
                member.line.clone_from(line);
            }
            moved.push(entry);
        }
        nodes.extend(solution.nodes.iter().map(|(id, at)| (*id, *at)));
    }
    if moved.is_empty() {
        return (
            built.clone(),
            rails.clone(),
            CorridorReport {
                before,
                ids: report_ids,
                ..CorridorReport::default()
            },
            CorridorCarry::default(),
        );
    }
    moved.sort_by(|a, b| a.id.cmp(&b.id));
    let after = conflicts(&group_members, &[], Some(&ground));
    let mut graph = built.clone();
    let mut out_rails = rails.clone();
    move_stretches(&mut graph.stretches, &moved_lines, &nodes);
    move_stretches(&mut out_rails.stretches, &moved_lines, &nodes);
    // a road and a railway that shared a node keep sharing it: the crossing is where it is after the step (spec 5.4)
    for (point, node) in &mut out_rails.shared {
        if let Some(at) = nodes.get(node) {
            *point = *at;
        }
    }
    (
        graph,
        out_rails,
        CorridorReport {
            before,
            after,
            moved,
            dropped: Vec::new(),
            ids: report_ids,
        },
        CorridorCarry::default(),
    )
}

/// The lines of `stretches` moved where `moved_lines` names them, and the ends of every stretch that ends at a node that
/// moved cut to its new position (spec 5.4): the arms of a junction and the stretches that are no members go with it.
fn move_stretches(
    stretches: &mut [Stretch],
    moved_lines: &BTreeMap<String, Vec<Pt>>,
    nodes: &BTreeMap<i64, Pt>,
) {
    for stretch in stretches {
        if let Some(line) = moved_lines.get(&stretch.id) {
            stretch.points.clone_from(line);
        }
        if let Some(at) = nodes.get(&stretch.start)
            && let Some(first) = stretch.points.first_mut()
        {
            *first = *at;
        }
        if let Some(at) = nodes.get(&stretch.end)
            && let Some(last) = stretch.points.last_mut()
        {
            *last = *at;
        }
    }
}

/// The groups of the members (spec 5.2): the sets that are connected by a neighbourhood or by an OpenStreetMap node two of
/// them may move, each in the order of the members and without the sets of a single member, which have nothing to solve.
fn groups_of(members: &[Member]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..members.len()).collect();
    for (a, _, b, _) in naves_core::corridor::neighbours(members) {
        join(&mut parent, a, b);
    }
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, member) in members.iter().enumerate() {
        if !member.free {
            continue;
        }
        for node in member.nodes {
            if node != NO_NODE {
                at.entry(node).or_default().push(i);
            }
        }
    }
    for indices in at.values() {
        for pair in indices.windows(2) {
            if let [a, b] = *pair {
                join(&mut parent, a, b);
            }
        }
    }
    let roots: Vec<usize> = (0..members.len()).map(|i| root(&mut parent, i)).collect();
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, root) in roots.into_iter().enumerate() {
        by_root.entry(root).or_default().push(i);
    }
    by_root
        .into_values()
        .filter(|group| group.len() > 1)
        .collect()
}

/// The root of the set `i` belongs to, with the path from `i` to it shortened.
fn root(parent: &mut [usize], i: usize) -> usize {
    let mut current = i;
    while let Some(&next) = parent.get(current) {
        if next == current {
            return current;
        }
        current = next;
    }
    current
}

/// The two sets of `a` and `b` merged.
fn join(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (root(parent, a), root(parent, b));
    if ra == rb {
        return;
    }
    if let Some(slot) = parent.get_mut(ra.max(rb)) {
        *slot = ra.min(rb);
    }
}

/// What the holds of a build are read from: the stretches of its graph and of its railways, the roundabouts among them, the
/// places where a road and a railway cross, and the arms that lead up to a bridge or a tunnel.
struct HoldSources {
    /// The ring each stretch of a roundabout belongs to, by the ring's lowest stretch id.
    ring_of: BTreeMap<String, String>,
    /// Where a road and a railway cross, by the id of each of the two stretches.
    crossings: BTreeMap<String, Vec<Pt>>,
    /// The bridge or tunnel each node leads to, by the node id.
    beside_bridge: BTreeMap<i64, String>,
}

impl HoldSources {
    /// The holds of `built` and `rails` (spec 5.2).
    fn of(built: &RoadGraph, rails: &Rails) -> HoldSources {
        // the rings hold their stretches whole: a roundabout's arc and its connections are what a piece is built for
        let mut ring_of: BTreeMap<String, String> = BTreeMap::new();
        for ring in rings(built).iter().filter(|ring| ring.roundabout) {
            let name = ring
                .stretches
                .iter()
                .filter_map(|&i| built.stretches.get(i))
                .map(|s| s.id.as_str())
                .min()
                .unwrap_or_default()
                .to_owned();
            for &i in &ring.stretches {
                if let Some(stretch) = built.stretches.get(i) {
                    ring_of.insert(stretch.id.clone(), name.clone());
                }
            }
        }
        // the places where two lines cross: the block, the barriers and the culvert stand where they stood, and a road
        // that passes under a bridge or crosses a track stays where it passes (spec 5.2: a crossing of two members is held).
        // A crossing may not be made or removed by the step.
        let joined = join_rails(built, rails);
        let mut crossings: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
        let mut note = |id: &str, at: Pt| {
            crossings.entry(id.to_owned()).or_default().push(at);
        };
        for crossing in road_rail_crossings(&joined.stretches) {
            for &index in &crossing.stretches {
                if let Some(stretch) = joined.stretches.get(index) {
                    note(&stretch.id, crossing.point);
                }
            }
        }
        for crossing in over_crossings(&joined) {
            for index in [crossing.upper, crossing.lower] {
                if let Some(stretch) = joined.stretches.get(index) {
                    note(&stretch.id, crossing.at);
                }
            }
        }
        // the 25 m of line on each side of a bridge and of a tunnel: what leads up to it does not bend there either
        let mut beside_bridge: BTreeMap<i64, String> = BTreeMap::new();
        for stretch in built.stretches.iter().chain(&rails.stretches) {
            if stretch.bridge || stretch.tunnel {
                for node in [stretch.start, stretch.end] {
                    if node != NO_NODE {
                        beside_bridge.insert(node, stretch.id.clone());
                    }
                }
            }
        }
        HoldSources {
            ring_of,
            crossings,
            beside_bridge,
        }
    }
}

/// The holds of every member (spec 5.2): a bridge and a tunnel with [`PLAN_BRIDGE_HOLD_M`] at each end, a tunnel whole, the
/// places where a road and a railway cross with [`PLAN_CROSSING_END_M`] at each side, a roundabout, a `naves:keep=yes` way
/// that the planning does not take, a stretch inside a lot and an end at the map's edge.
///
/// Nothing else holds a member: a wall and a leaning ground are what the solve moves, and the arms of a junction go with its
/// node. A junction of two roads is no hold either — the junction piece, the overlay rule and the junction angles are worked
/// out again on the moved lines, and a road that were held 10 m either side of every road it meets could never move away
/// from the track beside it. A place where two lines cross, one over the other or at grade, is one (spec 5.2): the step may
/// not make or remove a crossing, so a road that passes under a bridge stays where it passes.
fn hold_members(members: &mut [Member], built: &RoadGraph, rails: &Rails, held: &Holds<'_>) {
    let stretches: BTreeMap<&str, &Stretch> = built
        .stretches
        .iter()
        .chain(&rails.stretches)
        .map(|stretch| (stretch.id.as_str(), stretch))
        .collect();
    let HoldSources {
        ring_of: in_ring,
        crossings,
        beside_bridge,
    } = HoldSources::of(built, rails);
    let mut holds: BTreeMap<String, Vec<Hold>> = BTreeMap::new();
    for member in members.iter() {
        let found = holds_of(
            member,
            stretches.get(member.id.as_str()).copied(),
            &in_ring,
            &crossings,
            &beside_bridge,
            held,
        );
        if !found.is_empty() {
            holds.insert(member.id.clone(), found);
        }
    }
    for member in members.iter_mut() {
        if let Some(found) = holds.remove(&member.id) {
            member.holds = found;
        }
    }
}

/// The holds along one `member` (spec 5.2), with the stretch it is drawn from where the graph has one.
fn holds_of(
    member: &Member,
    stretch: Option<&Stretch>,
    in_ring: &BTreeMap<String, String>,
    crossings: &BTreeMap<String, Vec<Pt>>,
    beside_bridge: &BTreeMap<i64, String>,
    held: &Holds<'_>,
) -> Vec<Hold> {
    let mut found: Vec<Hold> = Vec::new();
    let length = line_length_m(&member.line);
    if let Some(stretch) = stretch {
        // a bridge and a tunnel are built where they are; a kept way and a lot's street stay as they are drawn
        let whole = |cause: Cause, by: &str| Hold {
            from_m: 0.0,
            to_m: length,
            cause,
            by: by.to_owned(),
        };
        if stretch.bridge || stretch.tunnel {
            let cause = if stretch.tunnel {
                Cause::Tunnel
            } else {
                Cause::Bridge
            };
            found.push(whole(cause, &stretch.id));
        }
        if stretch.held && !stretch.plan {
            found.push(whole(Cause::KeptByTag, &stretch.id));
        }
        if let Some(name) = in_ring.get(&stretch.id) {
            found.push(whole(Cause::Roundabout, name));
        }
        if let Some((lot, _)) = lot_at(held.lots, member) {
            found.push(whole(Cause::Lot, lot));
        }
    }
    // the block, the barriers and the culvert of a crossing, ten metres each side of it
    if let Some(points) = crossings.get(&member.id) {
        for &point in points {
            if let Some(along) = along_of(&member.line, point) {
                found.push(Hold {
                    from_m: (along - PLAN_CROSSING_END_M).max(0.0),
                    to_m: (along + PLAN_CROSSING_END_M).min(length),
                    cause: Cause::Crossing,
                    by: member.id.clone(),
                });
            }
        }
    }
    // an arm that leads up to a bridge or a tunnel keeps its last 25 m where it is drawn
    for (end, from_start) in [(member.nodes[0], true), (member.nodes[1], false)] {
        if end == NO_NODE {
            continue;
        }
        // the stretch of the bridge itself is held whole; this is the arm that ends where the bridge starts
        match beside_bridge.get(&end) {
            Some(bridge) if bridge != &member.id => found.push(if from_start {
                Hold {
                    from_m: 0.0,
                    to_m: PLAN_BRIDGE_HOLD_M.min(length),
                    cause: Cause::Bridge,
                    by: bridge.clone(),
                }
            } else {
                Hold {
                    from_m: (length - PLAN_BRIDGE_HOLD_M).max(0.0),
                    to_m: length,
                    cause: Cause::Bridge,
                    by: bridge.clone(),
                }
            }),
            _ => {}
        }
    }
    // an end at the map's edge moves nowhere: a move there changes where the line leaves the map
    for (at_start, end) in [
        (true, member.line.first().copied()),
        (false, member.line.last().copied()),
    ] {
        let Some(end) = end else {
            continue;
        };
        if at_edge(held.map_m, end) {
            found.push(Hold {
                from_m: if at_start { 0.0 } else { length },
                to_m: if at_start { STEP_M } else { length },
                cause: Cause::MapEdge,
                by: "map edge".to_owned(),
            });
        }
    }
    found
}

/// The lot of the group `lots` that `member` lies in, with the index of its polygon: a stretch whose middle is inside a lot
/// is held (spec 5.2), its access road was cut at the lot's edge before the corridor step looked at it.
fn lot_at<'a>(lots: &'a [LotGroup], member: &Member) -> Option<(&'a str, usize)> {
    let middle = middle_of(&member.line)?;
    for group in lots {
        for (k, (outer, holes)) in group.polygons.iter().enumerate() {
            if ring_contains(outer, middle) && !holes.iter().any(|hole| ring_contains(hole, middle))
            {
                return group.members.get(k).map(|id| (id.as_str(), k));
            }
        }
    }
    None
}

/// The middle of a line by its length, in map metres.
fn middle_of(line: &[Pt]) -> Option<Pt> {
    let total = line_length_m(line);
    if !total.is_finite() || line.is_empty() {
        return line.first().copied();
    }
    let mut walked = 0.0;
    for pair in line.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.last()) else {
            continue;
        };
        let step = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if walked + step >= total / 2.0 && step > 0.0 {
            let t = ((total / 2.0) - walked) / step;
            return Some((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
        walked += step;
    }
    line.last().copied()
}

/// Whether `p` lies inside the closed `ring` by the even-odd rule: the ray east of `p` is counted, edge by edge. The answer
/// depends on the ring's points and on nothing else, so a lot gives the same answer on every run.
fn ring_contains(ring: &[Pt], p: Pt) -> bool {
    let mut inside = false;
    for k in 0..ring.len() {
        let (Some(&a), Some(&b)) = (ring.get(k), ring.get((k + 1) % ring.len())) else {
            continue;
        };
        if (a.1 > p.1) != (b.1 > p.1) {
            let x = a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0);
            if x > p.0 {
                inside = !inside;
            }
        }
    }
    inside
}

/// How far along `line` its nearest point to `at` lies, in metres; `None` for a line without a point.
fn along_of(line: &[Pt], at: Pt) -> Option<f64> {
    let mut along = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for pair in line.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.last()) else {
            continue;
        };
        let step = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let t = if step > 0.0 {
            (((at.0 - a.0) * (b.0 - a.0) + (at.1 - a.1) * (b.1 - a.1)) / (step * step))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let foot = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
        let d = ((at.0 - foot.0).powi(2) + (at.1 - foot.1).powi(2)).sqrt();
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, along + t * step));
        }
        along += step;
    }
    best.map(|(_, along)| along)
}

/// Whether `at` lies at the edge of the map of extent `map_m`: within a sample step of one of its four sides.
fn at_edge(map_m: (Pt, Pt), at: Pt) -> bool {
    let ((min_x, min_y), (max_x, max_y)) = map_m;
    [at.0 - min_x, max_x - at.0, at.1 - min_y, max_y - at.1]
        .into_iter()
        .any(|d| d.is_finite() && d <= STEP_M)
}
