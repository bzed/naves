// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fords (water plan Task 7): what tags one, and what of the ground belongs to it.

use super::spans::Walk;
use super::{
    AABB, BANK_FREEBOARD_M, BTreeMap, BTreeSet, CrossingKind, FORD_DEPTH_M, FORD_MATCH_M, Feature,
    FeatureKind, FlowNetwork, GeomWithData, Line, Pt, RTree, WaterCrossing, WaterStep, segment_at,
    segment_crossing, stretch_ways,
};

/// A ford: where a road goes through a reach, and what of the ground belongs to it.
#[derive(Debug, Clone, PartialEq)]
pub struct FordZone {
    /// The id of the road stretch.
    pub line: String,
    /// The id of the reach.
    pub reach: String,
    /// Where they cross.
    pub at: Pt,
    /// The road's line near the crossing.
    road: Vec<(Pt, Pt)>,
    /// The box of everything within [`FordZone::road_m`] of the road, its lowest and its highest corner: most places asked
    /// for are far from a ford.
    within: (Pt, Pt),
    /// The part of the reach's line under the road, as segments with the metres along the reach where each starts.
    water: Vec<(Pt, Pt, f64)>,
    /// How far from [`FordZone::road`] the zone reaches.
    road_m: f64,
    /// Half the width of the bed of the reach.
    bed_half_m: f64,
    /// Half the width of the channel at the top of its banks.
    top_half_m: f64,
    /// How far below the bank top the bed of the ford lies.
    depth_m: f64,
}

impl FordZone {
    /// How deep the water over the bed of the ford is meant to be, in metres.
    #[must_use]
    pub fn water_depth_m(&self) -> f64 {
        self.depth_m - crate::water::BANK_FREEBOARD_M
    }

    /// The distance of `p` to the reach within the zone, and the metres along the reach of the place nearest.
    fn water_at(&self, p: Pt) -> Option<(f64, f64)> {
        self.water
            .iter()
            .map(|&(a, b, from)| {
                let (distance, t) = segment_at(p, a, b);
                (distance, from + (b.0 - a.0).hypot(b.1 - a.1) * t)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// How far the water at the ford lies lower with the levels `now` than with `first`, which its road was brought down to,
    /// in metres: so much higher than meant does the road stand in it.
    #[must_use]
    pub fn fallen_m(
        &self,
        first: &crate::water::levels::Levels,
        now: &crate::water::levels::Levels,
    ) -> f64 {
        self.water_at(self.at)
            .and_then(|(_, along)| {
                Some(first.bank_top(&self.reach, along)? - now.bank_top(&self.reach, along)?)
            })
            .unwrap_or(0.0)
    }

    /// Whether `p` lies on the road within the zone.
    fn on_road(&self, p: Pt) -> bool {
        let (lo, hi) = self.within;
        (lo.0..=hi.0).contains(&p.0)
            && (lo.1..=hi.1).contains(&p.1)
            && self
                .road
                .iter()
                .any(|&(a, b)| segment_at(p, a, b).0 <= self.road_m)
    }

    /// Whether `p` lies on the road and in the channel at the ford: the banks there are the road's to shape.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        self.holds_within(p, 0.0)
    }

    /// Whether `p` lies on the road and in the channel at the ford or up to `beside_m` metres from it: where the road comes
    /// down to the water, which the edge of its sheet reaches past the banks.
    #[must_use]
    pub fn holds_within(&self, p: Pt, beside_m: f64) -> bool {
        self.on_road(p)
            && self
                .water_at(p)
                .is_some_and(|(distance, _)| distance <= self.top_half_m + beside_m)
    }

    /// Whether `p` lies on the road and in the bed of the ford, in the water the road goes through.
    #[must_use]
    pub fn wet(&self, p: Pt) -> bool {
        self.on_road(p)
            && self
                .water_at(p)
                .is_some_and(|(distance, _)| distance <= self.bed_half_m + 1e-6)
    }

    /// The height of the ford's bed at `p`, from the bank top of the reach there.
    #[must_use]
    pub fn floor(&self, levels: &crate::water::levels::Levels, p: Pt) -> Option<f64> {
        let (_, along) = self.water_at(p)?;
        Some(levels.bank_top(&self.reach, along)? - self.depth_m)
    }
}

/// How deep below the bank top the bed of a ford of a reach of channel depth `depth_m` lies: [`FORD_DEPTH_M`] of
/// water under the surface, or the class's own depth where that is shallower.
#[must_use]
pub fn ford_depth(depth_m: f64) -> f64 {
    depth_m.min(FORD_DEPTH_M + BANK_FREEBOARD_M)
}

/// One thing that says "ford": the road way and the water way it names, and where.
struct FordTag {
    road: Option<i64>,
    water: Option<i64>,
    /// A reach and the metres along it, for a tag on the water's own node: it follows the line where it was moved.
    reach: Option<(String, f64)>,
    at: Pt,
}

/// The way of a reach: the head of its id.
fn reach_way(id: &str) -> Option<i64> {
    id.split('#').next()?.parse().ok()
}

fn ford_tags(net: &FlowNetwork, features: &[Feature], ford_ways: &BTreeSet<i64>) -> Vec<FordTag> {
    let (mut tags, only_paths) = node_tags(features);
    tags.extend(water_node_tags(net, &only_paths));
    tags.extend(way_tags(features, ford_ways));
    tags
}

/// The tags of the `ford` nodes on a road, and the places of those that lie on a path only.
fn node_tags(features: &[Feature]) -> (Vec<FordTag>, Vec<Pt>) {
    let mut road_nodes: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let mut water_nodes: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let mut path_nodes: BTreeSet<i64> = BTreeSet::new();
    for feature in features {
        let into = match feature.kind {
            FeatureKind::Road { .. } => Some(&mut road_nodes),
            FeatureKind::Waterway { .. } => Some(&mut water_nodes),
            FeatureKind::Path { .. } => {
                path_nodes.extend(feature.nodes.iter().copied());
                None
            }
            _ => None,
        };
        if let Some(into) = into {
            for &node in &feature.nodes {
                into.entry(node).or_default().insert(feature.way_id);
            }
        }
    }
    let mut tags = Vec::new();
    let mut only_paths: Vec<Pt> = Vec::new();
    for feature in features {
        let FeatureKind::WaterPoint {
            kind: WaterStep::Ford,
            ..
        } = feature.kind
        else {
            continue;
        };
        let (Some(&node), Some(&at)) = (feature.nodes.first(), feature.points.first()) else {
            continue;
        };
        let roads = road_nodes.get(&node);
        let waters = water_nodes.get(&node);
        if roads.is_none() && path_nodes.contains(&node) {
            only_paths.push(at);
            continue;
        }
        for &road in roads.into_iter().flatten() {
            match waters {
                Some(waters) => tags.extend(waters.iter().map(|&water| FordTag {
                    road: Some(road),
                    water: Some(water),
                    reach: None,
                    at,
                })),
                None => tags.push(FordTag {
                    road: Some(road),
                    water: None,
                    reach: None,
                    at,
                }),
            }
        }
    }
    (tags, only_paths)
}

/// The tags of the `ford` nodes of the water, on its lines as they are now; `only_paths` are those a path alone fords.
fn water_node_tags(net: &FlowNetwork, only_paths: &[Pt]) -> Vec<FordTag> {
    let mut tags = Vec::new();
    for reach in &net.reaches {
        let length = reach.length_m();
        for &(share, step, _) in &reach.steps {
            let Some(at) = reach.at(share) else {
                continue;
            };
            if step != WaterStep::Ford
                || only_paths
                    .iter()
                    .any(|&p| (p.0 - at.0).hypot(p.1 - at.1) < 1.0)
            {
                continue;
            }
            tags.push(FordTag {
                road: None,
                water: None,
                reach: Some((reach.id.clone(), share * length)),
                at,
            });
        }
    }
    tags
}

/// The tags of the road ways tagged `ford`: where one crosses a water way as OpenStreetMap draws both.
fn way_tags(features: &[Feature], ford_ways: &BTreeSet<i64>) -> Vec<FordTag> {
    way_tags_counted(features, ford_ways).0
}

/// [`way_tags`], and how many pairs of a road and a water segment it compared.
fn way_tags_counted(features: &[Feature], ford_ways: &BTreeSet<i64>) -> (Vec<FordTag>, usize) {
    let mut compared = 0;
    let mut tags = Vec::new();
    if ford_ways.is_empty() {
        return (tags, compared);
    }
    // the segments of the water, so that a road is compared with those near it only
    let waters: Vec<GeomWithData<Line<[f64; 2]>, i64>> = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Waterway { .. }))
        .flat_map(|f| f.points.windows(2).map(move |pair| (f.way_id, pair)))
        .filter_map(|(way, pair)| match pair {
            &[a, b] if [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) => {
                Some(GeomWithData::new(Line::new([a.0, a.1], [b.0, b.1]), way))
            }
            _ => None,
        })
        .collect();
    let tree = RTree::bulk_load(waters);
    for road in features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Road { .. }) && ford_ways.contains(&f.way_id))
    {
        for pair in road.points.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            if ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
                continue;
            }
            let envelope =
                AABB::from_corners([a.0.min(b.0), a.1.min(b.1)], [a.0.max(b.0), a.1.max(b.1)]);
            for water in tree.locate_in_envelope_intersecting(envelope) {
                let line = water.geom();
                let (c, d) = ((line.from[0], line.from[1]), (line.to[0], line.to[1]));
                compared += 1;
                if let Some(at) = segment_crossing(a, b, c, d) {
                    tags.push(FordTag {
                        road: Some(road.way_id),
                        water: Some(water.data),
                        reach: None,
                        at,
                    });
                }
            }
        }
    }
    (tags, compared)
}

/// Turns the crossing a `ford` tag names into a ford: the one of its two ways, the nearest to the tag. A bridge wins,
/// and a rail never fords.
pub(super) fn mark_fords(
    crossings: &mut [WaterCrossing],
    net: &FlowNetwork,
    features: &[Feature],
    ford_ways: &BTreeSet<i64>,
    bridged: &BTreeSet<(String, String)>,
) {
    let tags = ford_tags(net, features, ford_ways);
    if tags.is_empty() {
        return;
    }
    let mut by_way: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut by_reach: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, c) in crossings.iter().enumerate() {
        if c.rail {
            continue;
        }
        for way in stretch_ways(&c.line) {
            by_way.entry(way).or_default().push(i);
        }
        by_reach.entry(c.reach.clone()).or_default().push(i);
    }
    let mut fords: BTreeSet<usize> = BTreeSet::new();
    for tag in tags {
        let none = Vec::new();
        let candidates = match (&tag.reach, tag.road) {
            (Some((reach, _)), _) => by_reach.get(reach).unwrap_or(&none),
            (None, Some(road)) => by_way.get(&road).unwrap_or(&none),
            (None, None) => &none,
        };
        // a tag that names both ways is followed wherever they cross now, one that names a single line only near it
        let both = tag.road.is_some() && tag.water.is_some();
        let best = candidates
            .iter()
            .filter_map(|&i| {
                let c = crossings.get(i)?;
                if tag
                    .water
                    .is_some_and(|way| reach_way(&c.reach) != Some(way))
                {
                    return None;
                }
                let apart = match &tag.reach {
                    Some((_, along)) => (c.along_m - along).abs(),
                    None => (c.at.0 - tag.at.0).hypot(c.at.1 - tag.at.1),
                };
                (both || apart <= FORD_MATCH_M).then_some((apart, i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, i)) = best {
            fords.insert(i);
        }
    }
    for i in fords {
        if let Some(c) = crossings.get_mut(i)
            // an OpenStreetMap bridge wins, a closed one too
            && c.kind != (CrossingKind::Bridge { added: false })
            && !bridged.contains(&(c.reach.clone(), c.line.clone()))
        {
            c.kind = CrossingKind::Ford;
        }
    }
}

pub(super) fn ford_zone(
    crossing: &WaterCrossing,
    net: &FlowNetwork,
    walks: &[Walk],
    found: &[(usize, f64, f64)],
    near: &[(Pt, Pt)],
    road_m: f64,
    cell: f64,
) -> Option<FordZone> {
    let reach = net.reaches.iter().find(|r| r.id == crossing.reach)?;
    let channel = reach.channel;
    let bed_half = (channel.bed_m / 2.0).max(cell / 2.0);
    let mut water = Vec::new();
    for &(index, from, to) in found {
        // the reach the zone is read on only: its stations are the ones the levels know
        if net.reaches.get(index).map(|r| r.id.as_str()) != Some(crossing.reach.as_str()) {
            continue;
        }
        let Some(walk) = walks.get(index) else {
            continue;
        };
        let mut s = from;
        while s < to {
            let ahead = (s + cell.max(1.0)).min(to);
            if let (Some(a), Some(b)) = (walk.at(s), walk.at(ahead)) {
                water.push((a, b, s));
            }
            s = ahead;
        }
    }
    Some(FordZone {
        line: crossing.line.clone(),
        reach: crossing.reach.clone(),
        at: crossing.at,
        road: near.to_vec(),
        within: box_around(near, road_m),
        water,
        road_m,
        bed_half_m: bed_half,
        top_half_m: bed_half + channel.depth_m / channel.bank_slope.max(1e-3),
        depth_m: ford_depth(channel.depth_m),
    })
}

/// The box of everything within `reach_m` of the segments of `line`, a little more for the last bits of a distance.
fn box_around(line: &[(Pt, Pt)], reach_m: f64) -> (Pt, Pt) {
    let out = reach_m + 1e-3;
    let none = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    line.iter()
        .flat_map(|&(a, b)| [a, b])
        .fold(none, |(lo, hi), p| {
            (
                (lo.0.min(p.0 - out), lo.1.min(p.1 - out)),
                (hi.0.max(p.0 + out), hi.1.max(p.1 + out)),
            )
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::way_tags_counted;
    use crate::corridor::WaterClass;
    use crate::features::{Feature, FeatureKind, Source, classify};

    fn feature(way_id: i64, kind: FeatureKind, points: Vec<(f64, f64)>) -> Feature {
        Feature {
            id: format!("osm/way/{way_id}/0"),
            way_id,
            source: Source::Osm,
            kind,
            nodes: (0..)
                .take(points.len())
                .map(|n: i64| way_id * 1000 + n)
                .collect(),
            points,
        }
    }

    #[test]
    fn a_ford_way_is_compared_with_the_water_near_it_only() {
        // 50 streams of 100 segments each, 100 m apart, and 50 short fords, each across one of them
        let stream = FeatureKind::Waterway {
            class: WaterClass::Stream,
            width_m: None,
            intermittent: false,
            culvert: false,
            tunnel: false,
        };
        let track = classify(&[("highway".to_string(), "track".to_string())].into()).unwrap();
        let mut features = Vec::new();
        for n in 0..50 {
            let y = f64::from(n) * 100.0;
            let water = (0..=100).map(|k| (f64::from(k) * 10.0, y)).collect();
            features.push(feature(i64::from(n) + 1, stream.clone(), water));
            let road = vec![(505.0, y - 5.0), (505.0, y + 5.0)];
            features.push(feature(i64::from(n) + 101, track.clone(), road));
        }
        let fords: BTreeSet<i64> = (101..151).collect();
        let (tags, compared) = way_tags_counted(&features, &fords);
        assert_eq!(tags.len(), 50);
        assert!(compared <= 200, "{compared} pairs compared");
    }
}
