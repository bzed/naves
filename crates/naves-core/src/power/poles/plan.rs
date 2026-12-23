// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! From the sites of the lines to the poles they ask for: one per site, the joints as one pole or as end poles
//! beside it (design 5.2), and the heading of a pole (design 5.3).

use std::collections::{BTreeMap, BTreeSet};

use super::{Arm, Crowded, Interruption, Point, distance, models_of, unit};
use crate::objects::ObjectId;
use crate::power::lines::{LineSite, PowerLine, SiteKind};
use crate::power::models::{HV_TOWER, PoleModel, WOOD5, WOOD5_J};
use crate::power::{LineClass, POWER_PRESET};

/// An end pole beside a joint stands this far from it on its line.
const BESIDE_JOINT_M: f64 = 3.0;
/// And this far from a tower.
const BESIDE_TOWER_M: f64 = 6.0;
/// A tower of its own beside a joint of large lines stands at least this far from it on its line, and further where
/// another line leaves the joint at a small angle ([`beside_joint_m`]), up to [`TOWER_BESIDE_JOINT_MAX_M`].
const TOWER_BESIDE_JOINT_M: f64 = 12.0;
const TOWER_BESIDE_JOINT_MAX_M: f64 = 60.0;
/// What a tower of its own keeps between its arms and the outer conductor of a line beside it.
const TOWER_SIDE_GAP_M: f64 = 1.0;
/// The most line ends of large lines at one joint that are built; more than any real place has, and a bound on the
/// towers that have to be found room for.
pub(in crate::power) const JOINT_ENDS_MAX: usize = 32;
/// A span shorter than this is none.
const SHORTEST_M: f64 = 0.5;
/// The most a joint pole is turned from the line on its upper arm.
const JOINT_TURN_MAX: f64 = std::f64::consts::FRAC_PI_4;

/// A pole that is asked for.
#[derive(Debug)]
pub(super) struct Planned {
    pub(super) id: ObjectId,
    /// Where the line has it.
    pub(super) at: Point,
    pub(super) model: &'static PoleModel,
    pub(super) class: LineClass,
    pub(super) added: bool,
    /// The joint beside which it stands and how far from it: it moves along its line only away from the joint.
    pub(super) beside: Option<(Point, f64)>,
    /// Neither an end, a joint nor at the map edge.
    pub(super) droppable: bool,
    /// The joint pole that lines share, if it is one.
    pub(super) joint: Option<Joint>,
    /// Where it stands, once placed.
    pub(super) placed: Option<Point>,
}

/// The pole that the lines of a joint share.
#[derive(Debug, Clone, Default)]
pub(super) struct Joint {
    /// The next site of the two lines that run through.
    pub(super) pair: [Point; 2],
    /// The next site of the line on the upper arm of a joint pole.
    pub(super) third: Option<Point>,
}

/// A pole on a line.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stop {
    pub(super) node: usize,
    pub(super) arm: Arm,
}

/// The poles of one line, in order.
#[derive(Debug)]
pub(super) struct Run {
    pub(super) way: i64,
    pub(super) class: LineClass,
    pub(super) stops: Vec<Stop>,
    /// The last stop is wired to the first.
    pub(super) ring: bool,
}

/// What the lines ask for.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// The joint poles first, then the poles of the runs, in order.
    pub(super) nodes: Vec<Planned>,
    pub(super) runs: Vec<Run>,
    pub(super) interruptions: Vec<Interruption>,
    pub(super) crowded: Vec<Crowded>,
    /// The poles not asked for: those of lines too short for their offset.
    pub(super) dropped: usize,
}

/// What a line end at a joint gets.
#[derive(Debug, Clone, Copy)]
enum AtJoint {
    /// The shared pole of a node, on an arm.
    Shared(usize, Arm),
    /// An end pole of its own, this far from the joint.
    Beside(f64),
    /// A tower of its own, `m` from the joint towards the site `site` of its line, counted from this end; the sites
    /// in between are dropped.
    Tower { m: f64, site: usize },
    /// No site of the line is far enough for a tower of its own: the line is too short.
    Short,
    /// No room: the line is not built.
    Refused,
}

/// One line end at a joint: the line, whether it is its first site, and the next site.
#[derive(Debug, Clone, Copy)]
struct End {
    line: usize,
    first: bool,
    at: Point,
    next: Point,
    class: LineClass,
}

/// The node of a joint's site: the id is `node/<node>/way/<way>/<k>`.
fn joint_node(site: &LineSite) -> Option<i64> {
    if site.kind != SiteKind::Joint {
        return None;
    }
    site.id
        .feature
        .strip_prefix("node/")?
        .split('/')
        .next()?
        .parse()
        .ok()
}

/// The ends of the lines at each joint.
fn ends_at_joints(lines: &[&PowerLine]) -> BTreeMap<i64, Vec<End>> {
    let mut joints: BTreeMap<i64, Vec<End>> = BTreeMap::new();
    for (line, l) in lines.iter().enumerate() {
        let sites = &l.sites;
        let ends = [
            (sites.first(), sites.get(1), true),
            (
                sites.last(),
                sites.len().checked_sub(2).and_then(|i| sites.get(i)),
                false,
            ),
        ];
        for (site, next, first) in ends {
            if let (Some(site), Some(next)) = (site, next)
                && let Some(node) = joint_node(site)
            {
                joints.entry(node).or_default().push(End {
                    line,
                    first,
                    at: site.at,
                    next: next.at,
                    class: l.class,
                });
            }
        }
    }
    joints
}

/// The two ends that bend the least between them: the indices into `ends`.
fn straightest(ends: &[End]) -> Option<(usize, usize)> {
    let dirs: Vec<Point> = ends
        .iter()
        .map(|e| unit(e.at, e.next).unwrap_or((0.0, 0.0)))
        .collect();
    let mut best: Option<(f64, usize, usize)> = None;
    for (i, a) in dirs.iter().enumerate() {
        for (j, b) in dirs.iter().enumerate().skip(i + 1) {
            let dot = a.0 * b.0 + a.1 * b.1;
            if best.is_none_or(|(d, _, _)| dot < d) {
                best = Some((dot, i, j));
            }
        }
    }
    best.map(|(_, i, j)| (i, j))
}

/// The heading of the model's z axis towards `to`.
fn heading(to: Point) -> f64 {
    to.0.atan2(to.1)
}

/// The heading of a joint pole at `at` and the unit of its x axis: z towards the third line, turned by up to 45
/// degrees so that x lies along the mean of the pair.
pub(super) fn joint_heading(at: Point, pair: [Point; 2], third: Point) -> (f64, Point) {
    let [plus, minus] = pair;
    let to_third = unit(at, third).unwrap_or((0.0, 1.0));
    // the mean of the two directions of the line, not the chord: the spans may differ
    let along = unit(at, plus)
        .zip(unit(at, minus))
        .and_then(|(p, m)| unit(m, p))
        .unwrap_or((to_third.1, -to_third.0));
    // z is x turned left
    let mut z = (-along.1, along.0);
    if z.0 * to_third.0 + z.1 * to_third.1 < 0.0 {
        z = (-z.0, -z.1);
    }
    let cross = to_third.0 * z.1 - to_third.1 * z.0;
    let dot = to_third.0 * z.0 + to_third.1 * z.1;
    // counter-clockwise from the third line to z; a heading turns the other way
    let turn = cross.atan2(dot).clamp(-JOINT_TURN_MAX, JOINT_TURN_MAX);
    let yaw = heading(to_third) - turn;
    (yaw, (yaw.cos(), -yaw.sin()))
}

/// Whether the lines on the lower arm of a joint pole at `at` that heads `yaw` are on the wrong arms: the one on the +x
/// side, whose neighbour stands at `plus`, leaves less far that way than the one on the -x side. An arm without a line
/// counts as leaving straight along the pole, so that a line alone takes the arm nearer to it.
pub(in crate::power) fn arms_swapped(at: Point, yaw: f64, pair: [Option<Point>; 2]) -> bool {
    let x_axis = (yaw.cos(), -yaw.sin());
    let [across_plus, across_minus] = pair.map(|to| {
        to.and_then(|to| unit(at, to))
            .map_or(0.0, |d| d.0 * x_axis.0 + d.1 * x_axis.1)
    });
    across_minus > across_plus
}

/// The other arm of the lower cross of a joint pole; the upper arm stays.
pub(in crate::power) fn other_arm(arm: Arm) -> Arm {
    match arm {
        Arm::LowerPlus => Arm::LowerMinus,
        Arm::LowerMinus => Arm::LowerPlus,
        Arm::Main => Arm::Main,
    }
}

/// Decides what every line end at a joint gets and makes the joint poles.
fn joints(lines: &[&PowerLine], plan: &mut Plan) -> BTreeMap<(usize, bool), AtJoint> {
    let mut out = BTreeMap::new();
    for (node, ends) in ends_at_joints(lines) {
        let (small, large): (Vec<End>, Vec<End>) = ends
            .iter()
            .copied()
            .partition(|e| e.class == LineClass::Minor);
        if !large.is_empty() {
            out.extend(
                small
                    .iter()
                    .map(|e| ((e.line, e.first), AtJoint::Beside(BESIDE_TOWER_M))),
            );
            large_joint(node, &large, lines, plan, &mut out);
            continue;
        }
        let Some((i_a, i_b)) = straightest(&small) else {
            // one end alone: it ends at the node
            continue;
        };
        let (Some(&pa), Some(&pb)) = (small.get(i_a), small.get(i_b)) else {
            continue;
        };
        let third = (small.len() == 3)
            .then(|| (0..3).find(|&i| i != i_a && i != i_b))
            .flatten()
            .and_then(|i| small.get(i).map(|e| (i, *e)));
        let shared = plan.nodes.len();
        // which of the pair is on which side is settled when the poles stand
        let (model, arms) = match third {
            Some(_) => (&WOOD5_J, (Arm::LowerPlus, Arm::LowerMinus)),
            None => (&WOOD5, (Arm::Main, Arm::Main)),
        };
        plan.nodes.push(shared_pole(
            node,
            pa,
            model,
            Joint {
                pair: [pa.next, pb.next],
                third: third.map(|(_, t)| t.next),
            },
        ));
        out.insert((pa.line, pa.first), AtJoint::Shared(shared, arms.0));
        out.insert((pb.line, pb.first), AtJoint::Shared(shared, arms.1));
        for (i, e) in small.iter().enumerate() {
            if i == i_a || i == i_b {
                continue;
            }
            let at = if third.is_some() {
                AtJoint::Shared(shared, Arm::Main)
            } else {
                AtJoint::Beside(BESIDE_JOINT_M)
            };
            out.insert((e.line, e.first), at);
        }
    }
    out
}

/// The pole that lines share at the joint of `node`, where `end` has it.
fn shared_pole(node: i64, end: End, model: &'static PoleModel, joint: Joint) -> Planned {
    Planned {
        id: ObjectId {
            preset: POWER_PRESET.to_string(),
            feature: format!("node/{node}"),
            slot: 0,
        },
        at: end.at,
        model,
        class: end.class,
        added: false,
        beside: None,
        droppable: false,
        joint: Some(joint),
        placed: None,
    }
}

/// How far a tower of its own has to stand to the side of a line that passes it: its arms, that line's outer
/// conductor and a gap.
fn side_room_m() -> f64 {
    let outer = HV_TOWER
        .main
        .iter()
        .flat_map(|a| [a.front, a.back])
        .map(|[_, _, z]| z.abs())
        .fold(0.0, f64::max);
    let [_, _, arm] = HV_TOWER.half_box_m;
    arm + outer + TOWER_SIDE_GAP_M
}

/// How far from the joint a tower of its own stands on a line that leaves it in the direction `own`: far enough along
/// it to be `room_m` to the side of the line nearest in direction. `others` are the directions of the other ends built
/// at the joint; only those less than 90 degrees from `own` run beside it.
fn beside_joint_m(own: Point, others: impl Iterator<Item = Point>, room_m: f64) -> f64 {
    let sine = others
        .filter(|other| own.0 * other.0 + own.1 * other.1 > 0.0)
        .map(|other| (own.0 * other.1 - own.1 * other.0).abs())
        .fold(f64::INFINITY, f64::min);
    // no line beside it gives a quotient of 0, one in the same direction an infinite one; both are clamped
    (room_m / sine).clamp(TOWER_BESIDE_JOINT_M, TOWER_BESIDE_JOINT_MAX_M)
}

/// The site `k` of `sites`, counted from the first or from the last one.
fn site_from(sites: &[LineSite], first: bool, k: usize) -> Option<&LineSite> {
    let i = if first {
        Some(k)
    } else {
        sites.len().checked_sub(k + 1)
    };
    sites.get(i?)
}

/// The rounds in which the towers of their own of one joint settle: where each stands depends on the sites the others
/// head for.
const TOWER_ROUNDS: usize = 3;

/// Where the towers of their own of the ends `side` (all but the pair that runs through) go: for each end the first
/// site of its line that is far enough for the distance towards it, and that distance. `None` for an end without such
/// a site. Each round takes the others as the round before left them, so that the order of the ends does not matter.
fn side_towers(built: &[End], lines: &[&PowerLine], side: &[bool]) -> Vec<Option<(f64, usize)>> {
    let room = side_room_m();
    let sites: Vec<&[LineSite]> = built
        .iter()
        .map(|e| lines.get(e.line).map_or(&[][..], |l| l.sites.as_slice()))
        .collect();
    let mut towards: Vec<Option<Point>> = built.iter().map(|e| unit(e.at, e.next)).collect();
    let mut chosen: Vec<Option<(f64, usize)>> = vec![None; built.len()];
    for _ in 0..TOWER_ROUNDS {
        let before = towards.clone();
        for (i, ((e, &sites), &side)) in built.iter().zip(&sites).zip(side).enumerate() {
            if !side {
                continue;
            }
            let others = || {
                before
                    .iter()
                    .enumerate()
                    .filter(move |&(j, _)| j != i)
                    .filter_map(|(_, d)| *d)
            };
            let found = (1..sites.len()).find_map(|k| {
                let at = site_from(sites, e.first, k)?.at;
                let towards = unit(e.at, at)?;
                let m = beside_joint_m(towards, others(), room);
                (m + SHORTEST_M <= distance(e.at, at)).then_some((m, k, towards))
            });
            if let Some(slot) = chosen.get_mut(i) {
                *slot = found.map(|(m, k, _)| (m, k));
            }
            // an end that is not built runs beside no other
            if let Some(slot) = towards.get_mut(i) {
                *slot = found.map(|(_, _, d)| d);
            }
        }
    }
    chosen
}

/// What the ends of large lines at a joint get: the straightest pair runs through one tower, every other one ends on
/// a tower of its own on its line. There is no joint model, and a tower of its own is not wired to the others. A
/// single end stands at the node. Of more than [`JOINT_ENDS_MAX`] ends, in the order of the lines, the rest is not
/// built, and the joint is noted as crowded.
fn large_joint(
    node: i64,
    ends: &[End],
    lines: &[&PowerLine],
    plan: &mut Plan,
    out: &mut BTreeMap<(usize, bool), AtJoint>,
) {
    let (built, refused) = ends.split_at(ends.len().min(JOINT_ENDS_MAX));
    out.extend(
        refused
            .iter()
            .map(|e| ((e.line, e.first), AtJoint::Refused)),
    );
    if let Some(end) = refused.first() {
        let ways: BTreeSet<i64> = refused
            .iter()
            .filter_map(|e| lines.get(e.line).map(|l| l.way))
            .collect();
        plan.crowded.push(Crowded {
            at: end.at,
            ways: ways.into_iter().collect(),
        });
    }
    let Some((i_a, i_b)) = straightest(built) else {
        return;
    };
    let (Some(&pa), Some(&pb)) = (built.get(i_a), built.get(i_b)) else {
        return;
    };
    let shared = plan.nodes.len();
    plan.nodes.push(shared_pole(
        node,
        pa,
        &HV_TOWER,
        Joint {
            pair: [pa.next, pb.next],
            third: None,
        },
    ));
    let side: Vec<bool> = (0..built.len()).map(|i| i != i_a && i != i_b).collect();
    let towers = side_towers(built, lines, &side);
    for ((e, tower), side) in built.iter().zip(towers).zip(side) {
        let at = match tower {
            _ if !side => AtJoint::Shared(shared, Arm::Main),
            Some((m, head)) => AtJoint::Tower { m, site: head },
            None => AtJoint::Short,
        };
        out.insert((e.line, e.first), at);
    }
}

/// The sites of one line that stay, so that each end pole beside a joint has room: `offsets` are the distances of
/// the first and last pole from their site (0 for no offset). `None` if the line is too short.
fn trimmed(sites: &[LineSite], offsets: [f64; 2]) -> Option<Vec<&LineSite>> {
    let [start, end] = offsets;
    let mut kept: Vec<&LineSite> = sites.iter().collect();
    loop {
        let length = kept.len();
        let room = |a: usize, b: usize| {
            kept.get(a)
                .zip(kept.get(b))
                .map(|(a, b)| distance(a.at, b.at))
        };
        if length == 2 {
            let needed = if start + end > 0.0 {
                start + end + SHORTEST_M
            } else {
                0.0
            };
            return (room(0, 1)? >= needed).then_some(kept);
        }
        if start > 0.0 && room(0, 1)? < start + SHORTEST_M {
            kept.remove(1);
        } else if end > 0.0 && room(length - 1, length - 2)? < end + SHORTEST_M {
            kept.remove(length - 2);
        } else {
            return Some(kept);
        }
    }
}

/// The sites of a line without those that its towers of their own head past: `start` and `end` are the sites those
/// towers head for, counted from their end. `None` if the two pass each other.
fn past_towers(
    sites: &[LineSite],
    start: Option<usize>,
    end: Option<usize>,
) -> Option<Vec<LineSite>> {
    let last = sites.len().checked_sub(1)?;
    let low = start.unwrap_or(1);
    let high = end.map_or(last.saturating_sub(1), |k| last.saturating_sub(k));
    // one must not drop the site the other heads for; both may head for the other end of the line
    if start.is_some() && end.is_some() && low > high && !(low == last && high == 0) {
        return None;
    }
    Some(
        sites
            .iter()
            .enumerate()
            .filter(|&(i, _)| i == 0 || i == last || (low..=high).contains(&i))
            .map(|(_, s)| s.clone())
            .collect(),
    )
}

/// The stops of one line.
fn run(line: &PowerLine, l: usize, at: &BTreeMap<(usize, bool), AtJoint>, plan: &mut Plan) {
    let ring = line.sites.len() > 2
        && line.sites.first().map(|s| &s.id) == line.sites.last().map(|s| &s.id);
    let ends = [at.get(&(l, true)).copied(), at.get(&(l, false)).copied()];
    let offset = |end: Option<AtJoint>| match end {
        Some(AtJoint::Beside(m) | AtJoint::Tower { m, .. }) => m,
        _ => 0.0,
    };
    let heads_for = |end: Option<AtJoint>| match end {
        Some(AtJoint::Tower { site, .. }) => Some(site),
        _ => None,
    };
    let [first, last] = ends;
    let offsets = [offset(first), offset(last)];
    let refused = ends.iter().any(|e| matches!(e, Some(AtJoint::Refused)));
    let short = ends.iter().any(|e| matches!(e, Some(AtJoint::Short)));
    let reached = (!refused && !short)
        .then(|| past_towers(&line.sites, heads_for(first), heads_for(last)))
        .flatten();
    let sites = reached.as_deref().and_then(|sites| trimmed(sites, offsets));
    let Some(sites) = sites else {
        // its own poles and end poles, not the shared ones
        let shared = ends
            .iter()
            .filter(|e| matches!(e, Some(AtJoint::Shared(..))))
            .count();
        plan.dropped += line.sites.len().saturating_sub(shared);
        // a refused line is told of at its crowded joint
        if !refused && let Some(site) = line.sites.first() {
            plan.interruptions.push(Interruption {
                way: line.way,
                at: site.at,
            });
        }
        return;
    };
    plan.dropped += line.sites.len().saturating_sub(sites.len());
    let count = sites.len().saturating_sub(usize::from(ring));
    let mut stops = Vec::with_capacity(count);
    for (i, site) in sites.iter().enumerate().take(count) {
        let is_first = i == 0;
        let joint = if ring {
            None
        } else if is_first {
            first
        } else if i + 1 == sites.len() {
            last
        } else {
            None
        };
        let mut beside = None;
        let (through, end) = models_of(line.class);
        let (position, model) = match joint {
            Some(AtJoint::Shared(node, arm)) => {
                stops.push(Stop { node, arm });
                continue;
            }
            Some(AtJoint::Beside(m) | AtJoint::Tower { m, .. }) => {
                let next = sites.get(if is_first { 1 } else { count - 2 });
                let towards = next.and_then(|n| unit(site.at, n.at));
                let position =
                    towards.map_or(site.at, |d| (site.at.0 + m * d.0, site.at.1 + m * d.1));
                beside = Some((site.at, m));
                (position, end)
            }
            // a refused line and a short one have no sites
            Some(AtJoint::Refused | AtJoint::Short) => continue,
            None => {
                // a joint where nothing else ends is an end too
                let model = if matches!(site.kind, SiteKind::End | SiteKind::Joint) {
                    end
                } else {
                    through
                };
                (site.at, model)
            }
        };
        stops.push(Stop {
            node: plan.nodes.len(),
            arm: Arm::Main,
        });
        plan.nodes.push(Planned {
            id: site.id.clone(),
            at: position,
            model,
            class: line.class,
            added: site.kind == SiteKind::Added,
            beside,
            droppable: matches!(
                site.kind,
                SiteKind::Mapped | SiteKind::Bend | SiteKind::Added
            ),
            joint: None,
            placed: None,
        });
    }
    plan.runs.push(Run {
        way: line.way,
        class: line.class,
        stops,
        ring,
    });
}

/// The poles and towers all `lines` ask for. The towers come first: a small pole gives way to them.
pub(super) fn plan(lines: &[PowerLine]) -> Plan {
    let mut sorted: Vec<&PowerLine> = lines.iter().filter(|l| l.sites.len() >= 2).collect();
    sorted.sort_by(|a, b| {
        (a.class, a.way).cmp(&(b.class, b.way)).then_with(|| {
            a.sites
                .iter()
                .map(|s| &s.id)
                .cmp(b.sites.iter().map(|s| &s.id))
        })
    });
    let mut plan = Plan::default();
    let at = joints(&sorted, &mut plan);
    for class in [LineClass::High, LineClass::Minor] {
        for (l, line) in sorted.iter().enumerate().filter(|(_, l)| l.class == class) {
            run(line, l, &at, &mut plan);
        }
    }
    plan
}

/// The heading of the pole of node `n` at `at`, wired to `wires`: the neighbour's node, and whether the span ends at
/// this pole. A joint pole with three lines has its own ([`joint_heading`]).
pub(super) fn yaw(plan: &Plan, at: Point, wires: &[(usize, bool)]) -> f64 {
    let place = |m: usize| plan.nodes.get(m).and_then(|node| node.placed);
    let towards: Vec<(Option<Point>, bool)> =
        wires.iter().map(|&(m, ends)| (place(m), ends)).collect();
    yaw_towards(at, &towards)
}

/// [`yaw`] from where the neighbours stand.
pub(super) fn yaw_towards(at: Point, wires: &[(Option<Point>, bool)]) -> f64 {
    // the incoming span first
    let mut ordered = wires.to_vec();
    ordered.sort_by_key(|&(_, ends_here)| !ends_here);
    let dirs: Vec<Point> = ordered
        .iter()
        .filter_map(|&(to, _)| unit(at, to?))
        .collect();
    match dirs.as_slice() {
        [first, second, ..] => {
            let along = (second.0 - first.0, second.1 - first.1);
            if along.0.hypot(along.1) > 1e-9 {
                heading(along)
            } else {
                heading(*first)
            }
        }
        [only] => heading(*only),
        [] => 0.0,
    }
}
