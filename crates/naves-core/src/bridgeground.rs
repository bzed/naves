// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The decks of the placed bridges as the terrain shaping sees them.
//!
//! A [`BridgeSpan`] is one placed part of a bridge: a bridge model between its ports, or one step of a panel
//! grid, with the height of its deck surface at both ends and its [`PartShape`]. The terrain under it is shaped
//! from this and nothing else (see [`crate::conform::conform_bridges`]), so the deck's outline and height are
//! those of the placed network (a grid lengthened over a road, a model slid or grown, a grid that follows a
//! bend), not those of the OpenStreetMap line.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::bridgekind::{FILL_MAX_M, panel_slab};
use crate::catalog::{PartShape, PieceCatalog};
use crate::heightmap::Heightmap;
use crate::limits::earthwork_allowance_m;
use crate::profile::RoadStrip;
use crate::roadnet::RoadGraph;
use crate::roadplace::{PlacedKind, PlacedNetwork};

/// Ground points less than this from an end of a span are the end.
const EDGE_M: f64 = 1e-9;

/// One placed part of a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeSpan {
    /// The id of the bridge stretch it belongs to.
    pub stretch: String,
    /// Where the part's first port lies (`x` east, `y` north, in map metres) and the height of the deck surface
    /// there.
    pub first: (f64, f64, f64),
    /// The second port, and the deck height there.
    pub second: (f64, f64, f64),
    /// What is below the deck, measured from the first port; `across` is positive to the left of the way from
    /// the first port to the second.
    pub shape: PartShape,
    /// The strips of the road the bridge is part of, up to the next junction at each end (see
    /// [`bridge_spans`]); the shaping adds the strips that have a deck joint at one of its ports. None of them is
    /// another road under the deck.
    pub own_strips: Vec<usize>,
}

impl BridgeSpan {
    /// The distance between the ports on the map, in metres.
    #[must_use]
    pub fn length(&self) -> f64 {
        (self.second.0 - self.first.0).hypot(self.second.1 - self.first.1)
    }

    /// The unit vector from the first port to the second and the one to its left; `None` for a part that has no
    /// direction (the ports are the same point or not numbers).
    #[must_use]
    pub fn axes(&self) -> Option<((f64, f64), (f64, f64))> {
        let (dx, dy) = (self.second.0 - self.first.0, self.second.1 - self.first.1);
        let length = dx.hypot(dy);
        (length.is_finite() && length > EDGE_M).then(|| {
            let along = (dx / length, dy / length);
            (along, (-along.1, along.0))
        })
    }

    /// The height of the deck surface `along` metres from the first port (outside the span: at its end).
    #[must_use]
    pub fn deck_at(&self, along: f64) -> f64 {
        let length = self.length();
        if length > EDGE_M && along.is_finite() {
            let t = (along / length).clamp(0.0, 1.0);
            self.first.2 + (self.second.2 - self.first.2) * t
        } else {
            self.first.2
        }
    }

    /// `(along, across)` of the map point `p`: metres from the first port along the span and to the left of it.
    #[must_use]
    pub fn locate(&self, p: (f64, f64)) -> Option<(f64, f64)> {
        let (along, left) = self.axes()?;
        let (dx, dy) = (p.0 - self.first.0, p.1 - self.first.1);
        Some((dx * along.0 + dy * along.1, dx * left.0 + dy * left.1))
    }

    /// The map point `along` metres from the first port and `across` to the left of the span.
    #[must_use]
    pub fn point(&self, along: f64, across: f64) -> Option<(f64, f64)> {
        let (a, l) = self.axes()?;
        Some((
            self.first.0 + along * a.0 + across * l.0,
            self.first.1 + along * a.1 + across * l.1,
        ))
    }

    /// What hangs under the deck `along` metres from the first port, without what stands: the slice's hang.
    #[must_use]
    pub fn hang_at(&self, along: f64) -> f64 {
        let n = self.shape.underside.depth.len();
        if n == 0 {
            return 0.0;
        }
        let slice = if along.is_finite() && along > 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a slice index, clamped to the slices below"
            )]
            let i = (along / crate::catalog::SLICE_M).floor().min(1.0e9) as usize;
            i.min(n - 1)
        } else {
            0
        };
        self.shape
            .underside
            .hang
            .get(slice)
            .or_else(|| self.shape.underside.depth.get(slice))
            .copied()
            .unwrap_or(0.0)
            .max(0.0)
    }

    /// How far the part reaches from its axis at `along`, to either side: what hangs or stands there or the
    /// deck, whichever is wider.
    #[must_use]
    pub fn half_width_at(&self, along: f64) -> f64 {
        let n = self.shape.underside.half_width.len();
        if n == 0 {
            return self.shape.deck_half_width.max(0.0);
        }
        let slice = if along.is_finite() && along > 0.0 {
            // a slice index from a clamped, non-negative length
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a slice index, clamped to the slices below"
            )]
            let i = (along / crate::catalog::SLICE_M).floor().min(1.0e9) as usize;
            i.min(n - 1)
        } else {
            0
        };
        self.shape
            .underside
            .half_width
            .get(slice)
            .copied()
            .unwrap_or(0.0)
            .max(self.shape.deck_half_width)
            .max(0.0)
    }
}

/// `(x, z)` of a model's frame turned by `theta` into the map (the placement's `rotate`).
fn turned(x: f64, z: f64, theta: f64) -> (f64, f64) {
    let (s, c) = theta.sin_cos();
    (x * c + z * s, -x * s + z * c)
}

/// The ids of the stretches `slot` is made of: a junction piece carries two, a part split from a stretch is the
/// stretch.
fn stretch_ids(slot: &str) -> Vec<String> {
    slot.split('|')
        .map(|p| p.split('/').next().unwrap_or(p).to_string())
        .collect()
}

/// The node ids in a stretch id (`<way>:<start>-<end>`), for a stretch that the graph does not have; the ids of the
/// map's edge (negative) are left out. A negative id is written with its own minus sign: `-5--6` is the ids -5 and -6.
fn node_ids(id: &str) -> Vec<String> {
    let Some((_, nodes)) = id.split_once(':') else {
        return Vec::new();
    };
    let (start_is_edge, rest) = match nodes.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, nodes),
    };
    let Some((start, end)) = rest.split_once('-') else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if !start_is_edge && !start.is_empty() {
        out.push(start.to_string());
    }
    if !end.is_empty() && !end.starts_with('-') {
        out.push(end.to_string());
    }
    out
}

/// The nodes of every stretch of the placed network, by the id of the stretch a slot names (without the `/...` of
/// a piece cut from it): the nodes of the graph's stretch as it is, which is not what its id spells after a
/// clean-up moved an end. A stretch that was cut into pieces has the ends of the pieces that no other piece of it
/// shares. A stretch the graph does not have is read from its id. The ids of the map's edge (negative) are left
/// out.
fn nodes_of_stretches(graph: &RoadGraph) -> BTreeMap<String, Vec<String>> {
    // per base id: the number of pieces and how many pieces have each node
    let mut count: BTreeMap<String, (usize, BTreeMap<i64, usize>)> = BTreeMap::new();
    for s in &graph.stretches {
        let base = s.id.split('/').next().unwrap_or(&s.id).to_string();
        let (pieces, nodes) = count.entry(base).or_default();
        *pieces += 1;
        for node in [s.start, s.end] {
            *nodes.entry(node).or_default() += 1;
        }
    }
    count
        .into_iter()
        .map(|(base, (pieces, nodes))| {
            let ends = nodes
                .into_iter()
                // the ends of one piece are all there is; of several, the nodes that only one piece has
                .filter(|&(node, n)| node > 0 && (pieces == 1 || n == 1))
                .map(|(node, _)| node.to_string())
                .collect();
            (base, ends)
        })
        .collect()
}

/// The stretches of the road `bridge` is part of: itself and, through every node where exactly two stretches
/// meet, the stretches beyond it, up to the next junction at each end.
fn chain_of(
    bridge: &str,
    nodes_of: &dyn Fn(&str) -> Vec<String>,
    at_node: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut chain = BTreeSet::from([bridge.to_string()]);
    let mut queue = VecDeque::from([bridge.to_string()]);
    while let Some(id) = queue.pop_front() {
        for node in nodes_of(&id) {
            let here = at_node.get(&node);
            if let Some(here) = here.filter(|h| h.len() == 2) {
                for other in here {
                    if chain.insert(other.clone()) {
                        queue.push_back(other.clone());
                    }
                }
            }
        }
    }
    chain
}

/// The placed parts of every bridge in `strips`, in the order of the strips and of the decks in them, from the
/// heights the height solve gave their joints. A deck whose model is not in `catalog` (and is not its panel)
/// is left out.
#[must_use]
pub fn bridge_spans(
    net: &PlacedNetwork,
    strips: &[RoadStrip],
    catalog: &PieceCatalog,
    graph: &RoadGraph,
) -> Vec<BridgeSpan> {
    let slab = panel_slab(catalog);
    let known = nodes_of_stretches(graph);
    let nodes_of = |id: &str| {
        let base = id.split('/').next().unwrap_or(id);
        known.get(base).cloned().unwrap_or_else(|| node_ids(base))
    };
    let mut at_node: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for road in &net.roads {
        for id in stretch_ids(&road.slot.stretch) {
            for node in nodes_of(&id) {
                at_node.entry(node).or_default().insert(id.clone());
            }
        }
    }
    let mut own: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut out = Vec::new();
    for strip in strips {
        for (segment, pair) in strip.joints.windows(2).enumerate() {
            let [from, to] = pair else { continue };
            if !strip.bridge.get(segment).copied().unwrap_or(false) {
                continue;
            }
            let Some(road) = strip.slots.get(segment).and_then(|i| net.roads.get(*i)) else {
                continue;
            };
            if road.kind != PlacedKind::Bridge {
                continue;
            }
            // a step of a lengthened panel grid starts where the placed panel does: the strip's joint before the first
            // step is the end of the junction piece that the grid lies over, inside the deck (the height is the joint's)
            let (from, to) = if slab.is_some_and(|s| s.model == road.model) {
                (
                    (road.start.x, road.start.y, from.2),
                    (road.end.x, road.end.y, to.2),
                )
            } else {
                (*from, *to)
            };
            let chord = (to.0 - from.0).hypot(to.1 - from.1);
            let (shape, reversed) = if let Some(model) =
                catalog.bridges().iter().find(|m| m.model == road.model)
            {
                // the model's first port is at the road's start, or, where it lies the other way round the
                // stretch, at its end
                let (dx, dz) = turned(model.start.x, model.start.z, road.origin.heading);
                let port = (road.origin.x + dx, road.origin.y + dz);
                let near = |p: (f64, f64)| (port.0 - p.0).hypot(port.1 - p.1);
                let reversed = near((road.end.x, road.end.y)) < near((road.start.x, road.start.y));
                (model.shape(), reversed)
            } else if let Some(slab) = slab.filter(|s| s.model == road.model) {
                (
                    PartShape::level(chord, slab.thickness * road.scale, road.width / 2.0),
                    false,
                )
            } else {
                continue;
            };
            let (first, second) = if reversed { (to, from) } else { (from, to) };
            let own_strips = own
                .entry(road.slot.stretch.clone())
                .or_insert_with(|| {
                    let chain = chain_of(&road.slot.stretch, &nodes_of, &at_node);
                    strips
                        .iter()
                        .enumerate()
                        .filter(|(_, strip)| {
                            strip
                                .slots
                                .iter()
                                .filter_map(|i| net.roads.get(*i))
                                .any(|r| {
                                    stretch_ids(&r.slot.stretch)
                                        .iter()
                                        .any(|id| chain.contains(id))
                                })
                        })
                        .map(|(i, _)| i)
                        .collect()
                })
                .clone();
            out.push(BridgeSpan {
                stretch: road.slot.stretch.clone(),
                first,
                second,
                shape,
                own_strips,
            });
        }
    }
    out
}

/// Ports of one bridge closer than this are one place: the joint of two of its parts, not an end of its deck.
const SAME_PORT_M: f64 = 0.5;

/// An end of a bridge's deck that stands higher above the original ground than the bridge can stand there (see
/// [`decks_far_from_ground`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DeckAboveGround {
    /// The id of the bridge stretch.
    pub stretch: String,
    /// The end of the deck, in map metres.
    pub at: (f64, f64),
    /// How far the deck's surface is above the original ground there, in metres.
    pub above_m: f64,
    /// How far it may be: the earthwork allowance of the road there, or for a panel grid what hangs below the panel
    /// plus [`FILL_MAX_M`] and the clearance over a road or line under it.
    pub limit_m: f64,
}

/// The bridges of `spans` with an end of their deck higher above the original ground `base` than they can stand there,
/// one for each bridge at the end that is furthest over its limit, in the order of the ids. An end of a deck is a port
/// of one of its parts that no other part of the same bridge shares. Its limit is the road's earthwork allowance
/// ([`earthwork_allowance_m`] of the ground's side slope across the deck there, the limit of `road_far_from_ground`): the
/// end of a deck is where the road goes on, on the same embankment. For a panel grid it is what hangs below the panel
/// plus [`FILL_MAX_M`] (a grid has no posts and rests on its ends), plus the clearance it keeps over a road or line under
/// it: `panel` gives `None` for a bridge that is no panel grid and, for one that is, the clearance wanted under it (0 with
/// nothing under it). A deck below the ground is not judged here (that is `bridge_buried`).
#[must_use]
pub fn decks_far_from_ground(
    spans: &[BridgeSpan],
    base: &Heightmap,
    panel: &dyn Fn(&str) -> Option<f64>,
) -> Vec<DeckAboveGround> {
    let mut by_bridge: BTreeMap<&str, Vec<&BridgeSpan>> = BTreeMap::new();
    for span in spans {
        by_bridge
            .entry(span.stretch.as_str())
            .or_default()
            .push(span);
    }
    let mut out = Vec::new();
    for (stretch, parts) in by_bridge {
        let ports: Vec<((f64, f64, f64), &BridgeSpan)> = parts
            .iter()
            .flat_map(|span| [(span.first, *span), (span.second, *span)])
            .collect();
        let is_panel = panel(stretch);
        let mut worst: Option<DeckAboveGround> = None;
        for (k, (port, span)) in ports.iter().enumerate() {
            let shared = ports.iter().enumerate().any(|(j, (other, _))| {
                j != k && (other.0 - port.0).hypot(other.1 - port.1) < SAME_PORT_M
            });
            if shared {
                continue;
            }
            let ground = f64::from(base.sample(port.0, port.1).height);
            let above = port.2 - ground;
            let limit = if let Some(under) = is_panel {
                under + span.shape.reach_down + FILL_MAX_M
            } else {
                let slope = span.axes().map_or(f64::NAN, |(along, _)| {
                    crate::sideslope::slope_across(
                        base,
                        (port.0 - along.0, port.1 - along.1),
                        (port.0 + along.0, port.1 + along.1),
                    )
                });
                earthwork_allowance_m(slope)
            };
            if !(above.is_finite() && limit.is_finite() && above > limit) {
                continue;
            }
            if worst
                .as_ref()
                .is_none_or(|w| above - limit > w.above_m - w.limit_m)
            {
                worst = Some(DeckAboveGround {
                    stretch: stretch.to_string(),
                    at: (port.0, port.1),
                    above_m: above,
                    limit_m: limit,
                });
            }
        }
        out.extend(worst);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{node_ids, nodes_of_stretches};
    use crate::catalog::Family;
    use crate::roadnet::{RoadGraph, Stretch};

    fn piece(id: &str, start: i64, end: i64) -> Stretch {
        Stretch {
            service: false,
            id: id.to_string(),
            family: Family::Asf3,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            points: vec![(0.0, 0.0), (1.0, 0.0)],
            start,
            end,
            bridge_kind: None,
            bridge_offset: 0.0,
            use_sidepath: false,
            oneway: crate::features::Oneway::No,
            paved_m: 0.0,
            unpaved_m: 0.0,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: crate::catalog::RoadLook::Own,
            path: false,
            ways: Vec::new(),
        }
    }

    #[test]
    fn a_stretch_cut_into_pieces_has_the_ends_that_only_one_piece_has() {
        // `5:1-2` was cut at nodes 8 and 9 (a clean-up); its id still spells 1 and 2
        let graph = RoadGraph {
            stretches: vec![
                piece("5:1-2", 1, 8),
                piece("5:1-2/approach0", 8, 9),
                piece("5:1-2/side0", 9, 2),
                piece("6:3-4", 3, 4),
                piece("7:-1-5", -1, 5),
            ],
            crossings: Vec::new(),
        };
        let nodes = nodes_of_stretches(&graph);
        assert_eq!(
            nodes.get("5:1-2"),
            Some(&vec!["1".to_string(), "2".to_string()])
        );
        // one piece: both of its ends, but not the map's edge
        assert_eq!(
            nodes.get("6:3-4"),
            Some(&vec!["3".to_string(), "4".to_string()])
        );
        assert_eq!(nodes.get("7:-1-5"), Some(&vec!["5".to_string()]));
    }

    #[test]
    fn the_nodes_of_an_id_leave_out_the_ids_of_the_maps_edge() {
        assert_eq!(node_ids("7:12-34"), ["12", "34"]);
        assert_eq!(node_ids("7:-12-34"), ["34"]);
        assert_eq!(node_ids("7:12--34"), ["12"]);
        assert_eq!(node_ids("7:-12--34"), Vec::<String>::new());
        assert_eq!(node_ids("no colon"), Vec::<String>::new());
    }
}
