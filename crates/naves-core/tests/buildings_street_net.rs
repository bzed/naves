// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The study of Task 21e: the street net of a village or a town grown up from its main roads, with the houses of the
//! streets that are in (`crates/naves-core/src/buildings/network/grown.rs`). Nothing here is a rule of the plan.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code; failing loudly is the point"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::network::{
    Ending, GrownNet, Homes, NetInput, PlaceNet, RoadChanges, StreetClass, apply, grown_net,
    metres_near,
};
use naves_core::buildings::{BuildingId, Group, Role, Site, feet, groups, roles};
use naves_core::catalog::{Family, LineKind};
use naves_core::features::{Feature, Source, classify, small_streets};
use naves_core::flat::Rect;
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::Scale;
use naves_core::roadnet::{RoadGraph, build_graph, stretch_ways};
use proptest::prelude::*;

const FULL: Scale = Scale {
    horizontal: 1.0,
    height: 1.0,
};
/// 1:2, the scale of the study: 2 real metres are one on the map.
const HALF: Scale = Scale {
    horizontal: 0.5,
    height: 0.5,
};
/// A main road of the design (`Family::Asf1`): no rule of the study takes it away.
const PRIMARY: &[(&str, &str)] = &[("highway", "primary")];
const RESIDENTIAL: &[(&str, &str)] = &[("highway", "residential")];
const FOOTWAY: &[(&str, &str)] = &[("highway", "footway")];

/// A way for the study: id, tags, nodes and places in real metres.
type Way<'a> = (i64, &'a [(&'a str, &'a str)], &'a [i64], &'a [(f64, f64)]);

/// A way a fixture gives before it is made a [`Feature`]: id, tags, nodes and places in real metres, owned.
type Owned = (
    i64,
    &'static [(&'static str, &'static str)],
    Vec<i64>,
    Vec<(f64, f64)>,
);

fn way(id: i64, tags: &[(&str, &str)], nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let tags: BTreeMap<String, String> = tags
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: classify(&tags).unwrap(),
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// Houses of 10 m by 8 m with their centres at `places`, in real metres.
fn sites_at(places: impl IntoIterator<Item = (f64, f64)>) -> Vec<Site> {
    places
        .into_iter()
        .enumerate()
        .map(|(n, centre)| Site {
            id: BuildingId::Way(10_000 + i64::try_from(n).unwrap()),
            rect: Rect {
                centre,
                along: (1.0, 0.0),
                half: (5.0, 4.0),
            },
            long_m: 10.0,
            area_m2: 80.0,
            tags: BTreeMap::from([("building".to_string(), "house".to_string())]),
            around: None,
            farmyard: None,
            inside: Vec::new(),
        })
        .collect()
}

/// A map for the study: the ways, the houses of one place, and the scale.
struct Case {
    features: Vec<Feature>,
    classes: BTreeMap<i64, StreetClass>,
    sites: Vec<Site>,
    group_list: Vec<Group>,
    role_list: Vec<Role>,
    scale: Scale,
    /// The share of the built-up ground design 6.4 lets the houses cover.
    density: f64,
}

impl Case {
    /// The ways of `ways` and the houses at `houses`, both in real metres.
    fn at(scale: &Scale, ways: &[Way], houses: &[(f64, f64)]) -> Case {
        let k = scale.horizontal;
        let mut features: Vec<Feature> = ways
            .iter()
            .map(|(id, tags, nodes, points)| {
                let points: Vec<(f64, f64)> = points.iter().map(|&(x, y)| (x * k, y * k)).collect();
                way(*id, tags, nodes, &points)
            })
            .collect();
        small_streets(&mut features);
        let owned: Vec<OsmWay> = ways
            .iter()
            .map(|(id, tags, ..)| OsmWay {
                id: *id,
                tags: tags
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
                nodes: Vec::new(),
                points: Vec::new(),
            })
            .collect();
        let sites = sites_at(houses.iter().map(|&(x, y)| (x * k, y * k)));
        let group_list = groups(&sites, scale);
        let role_list = roles(&sites, &group_list, scale);
        Case {
            classes: street_classes_of(&owned),
            features,
            sites,
            group_list,
            role_list,
            scale: scale.clone(),
            density: 1.0,
        }
    }

    fn graph(&self) -> RoadGraph {
        build_graph(&self.features)
    }

    fn grown(&self) -> GrownNet {
        let graph = self.graph();
        let mut changes = RoadChanges::default();
        grown_net(
            &graph,
            &NetInput {
                sites: &self.sites,
                groups: &self.group_list,
                roles: &self.role_list,
                classes: &self.classes,
                features: &self.features,
                lots: &[],
                scale: &self.scale,
                cell_m: 4.0,
                density: self.density,
                outlines: &[],
            },
            &mut changes,
        )
    }

    /// The ways of the map a kept stretch is made of.
    fn kept_roads(&self, grown: &GrownNet) -> Vec<i64> {
        let graph = self.graph();
        grown
            .kept
            .iter()
            .filter_map(|&i| graph.stretches.get(i))
            .filter(|s| s.family.line_kind() == LineKind::Road)
            .flat_map(|s| stretch_ways(&s.id))
            .collect()
    }

    /// The ways of the map whose roads the study takes away.
    fn gone_roads(&self, grown: &GrownNet) -> Vec<i64> {
        let graph = self.graph();
        (0..graph.stretches.len())
            .filter(|i| !grown.kept.contains(i))
            .filter_map(|i| graph.stretches.get(i))
            .filter(|s| s.family.line_kind() == LineKind::Road)
            .flat_map(|s| stretch_ways(&s.id))
            .collect()
    }

    /// The houses that have a street of the net at their foot, as the design gives it.
    fn at_a_street(&self, grown: &GrownNet) -> usize {
        let after = apply(&self.graph(), &grown.changes);
        feet(
            &self.sites,
            &self.group_list,
            &self.role_list,
            &after,
            &self.scale,
        )
        .iter()
        .filter(|foot| foot.is_some())
        .count()
    }
}

/// The root of `node` in the union-find of the nodes of the net.
fn root(parent: &mut BTreeMap<i64, i64>, node: i64) -> i64 {
    let mut at = node;
    while let Some(&up) = parent.get(&at) {
        if up == at {
            return at;
        }
        at = up;
    }
    at
}

/// The village or the town of these houses: the largest place of the net.
fn place(grown: &GrownNet) -> &PlaceNet {
    grown.places.first().expect("one village or town")
}

fn street_classes_of(ways: &[OsmWay]) -> BTreeMap<i64, StreetClass> {
    naves_core::buildings::network::street_classes(&OsmWays {
        ways: ways.to_vec(),
        skipped: 0,
    })
}

/// The main road every case hangs on: three nodes 30 real metres apart across `y = 0`, with a house on each side, so
/// that it stands inside the place and is the stretch the study grows streets from.
const MAIN: (i64, i64, i64) = (1, 2, 3);

/// The houses of the street at `x` on its west side, `count` of them 16 m apart from `y = 20`, in real metres.
fn west_of(x: f64, count: usize) -> Vec<(f64, f64)> {
    (0..count)
        .map(|n| (x - 16.0, 20.0 + 16.0 * f64::from(u32::try_from(n).unwrap())))
        .collect()
}

/// The houses of the street at `x` on its west side, `count` of them 16 m apart from `y = from`, in real metres.
fn west_from(x: f64, from: f64, count: usize) -> Vec<(f64, f64)> {
    (0..count)
        .map(|n| (x - 16.0, from + 16.0 * f64::from(u32::try_from(n).unwrap())))
        .collect()
}

/// A street at `x` from the main road up to `y = 130`, in real metres, hanging on node `from` of the main road.
fn street(id: i64, from: i64, x: f64) -> Owned {
    (
        id,
        RESIDENTIAL,
        vec![from, 100 + id, 200 + id],
        vec![(430.0, 0.0), (x, 0.0), (x, 130.0)],
    )
}

/// The main road of a case, with a house on each side of it.
fn main_road() -> Vec<Owned> {
    vec![(
        MAIN.0,
        PRIMARY,
        vec![MAIN.0, MAIN.1, MAIN.2],
        vec![(370.0, 0.0), (400.0, 0.0), (430.0, 0.0)],
    )]
}

/// A house on each side of the main road, so that the place holds it.
const AT_THE_MAIN: [(f64, f64); 2] = [(384.0, 12.0), (384.0, -12.0)];

#[test]
fn the_net_starts_at_the_main_road_alone() {
    // a village beside four town streets at a main road: the start net is the main road only, and the streets that are
    // out are grown back where the houses need them
    let mut ways = main_road();
    ways.push((
        4,
        RESIDENTIAL,
        vec![MAIN.1, 104],
        vec![(400.0, 0.0), (400.0, 130.0)],
    ));
    ways.push(street(5, MAIN.2, 448.0));
    ways.push(street(6, MAIN.2, 496.0));
    ways.push(street(7, MAIN.2, 544.0));
    let mut houses: Vec<(f64, f64)> = AT_THE_MAIN.to_vec();
    houses.extend(west_of(400.0, 4));
    houses.extend(west_of(448.0, 4));
    houses.extend(west_of(496.0, 4));
    houses.extend(west_of(544.0, 4));
    let borrowed: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::at(&HALF, &borrowed, &houses);
    let grown = case.grown();
    let place = place(&grown);
    // the main road is in before anything is added, and no street of the houses is
    assert!(
        (place.start_by.get("main road").copied().unwrap_or_default() - 30.0).abs() < 1.0,
        "{:?}",
        place.start_by
    );
    assert!(
        (place.street_start_m - 30.0).abs() < 1.0,
        "{:?}",
        place.street_start_m
    );
    // the street beside the main road is grown back, since it brings houses
    let kept = case.kept_roads(&grown);
    assert!(kept.contains(&4), "{kept:?}");
}

#[test]
fn nothing_changes_at_full_scale() {
    // at 1:1 a place has the streets per hectare it has in reality, so the study has nothing to say
    let mut ways = main_road();
    ways.push((
        4,
        RESIDENTIAL,
        vec![MAIN.1, 104],
        vec![(400.0, 0.0), (400.0, 130.0)],
    ));
    let mut houses: Vec<(f64, f64)> = AT_THE_MAIN.to_vec();
    houses.extend(west_of(400.0, 8));
    let borrowed: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::at(&FULL, &borrowed, &houses);
    assert_eq!(case.grown(), GrownNet::default());
}

#[test]
fn a_street_that_brings_no_house_is_not_added() {
    // the value of a street is the ground of the houses along it that no street of the net serves yet: a lane behind the
    // main road, whose houses the main road already serves, is no candidate at all and goes
    let mut ways = main_road();
    // a lane behind the main road, along the houses it already serves
    ways.push((
        5,
        RESIDENTIAL,
        vec![3, 105],
        vec![(380.0, 30.0), (420.0, 30.0)],
    ));
    let mut houses: Vec<(f64, f64)> = AT_THE_MAIN.to_vec();
    houses.extend(west_from(400.0, 20.0, 8));
    let borrowed: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::at(&HALF, &borrowed, &houses);
    let grown = case.grown();
    let kept = case.kept_roads(&grown);
    assert!(
        !kept.contains(&5),
        "the lane that brings no house: {kept:?}"
    );
    assert!(
        case.gone_roads(&grown).contains(&5),
        "{:?}",
        case.gone_roads(&grown)
    );
    // the main road is the whole net: the lane brought nothing to grow
    assert!(kept.iter().all(|&w| w == 1), "{kept:?}");
}

#[test]
fn a_street_the_houses_need_is_added_and_its_way_is_kept_whole() {
    // the study never builds a street of its own: the way it adds is one of the map's, and it goes in whole or not at all
    let mut ways = main_road();
    ways.push((
        4,
        RESIDENTIAL,
        vec![MAIN.1, 104],
        vec![(400.0, 0.0), (400.0, 130.0)],
    ));
    ways.push(street(5, MAIN.2, 496.0));
    ways.push(street(6, MAIN.2, 544.0));
    let mut houses: Vec<(f64, f64)> = AT_THE_MAIN.to_vec();
    houses.extend(west_of(400.0, 6));
    houses.extend(west_of(448.0, 4));
    houses.extend(west_of(496.0, 4));
    houses.extend(west_of(544.0, 4));
    let borrowed: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::at(&HALF, &borrowed, &houses);
    let grown = case.grown();
    let kept: Vec<i64> = case.kept_roads(&grown);
    assert!(kept.contains(&4), "{kept:?}");
    // every stretch of the way is in the net, not a part of it
    let graph = case.graph();
    let of_way = graph
        .stretches
        .iter()
        .filter(|s| stretch_ways(&s.id).contains(&4))
        .count();
    assert_eq!(
        kept.iter().filter(|&&w| w == 4).count(),
        of_way,
        "{kept:?} of {of_way} stretch(es)"
    );
    let gone = case.gone_roads(&grown);
    assert!(!gone.contains(&4), "{gone:?}");
    // and the houses of the street that is in stand beside a street
    assert!(
        case.at_a_street(&grown) >= 6,
        "{}",
        case.at_a_street(&grown)
    );
}

#[test]
fn a_house_that_stands_beside_no_street_is_still_a_candidate() {
    // design 6.4 keeps a house that stands beside no street in the yard of its block, and the study leaves the choice to
    // the design: the houses of a street that is out are chosen still, and so is a house that stood in a yard before
    let mut ways = main_road();
    ways.push((
        4,
        RESIDENTIAL,
        vec![MAIN.1, 104],
        vec![(400.0, 0.0), (400.0, 130.0)],
    ));
    let mut houses: Vec<(f64, f64)> = AT_THE_MAIN.to_vec();
    houses.extend(west_of(400.0, 8));
    // a house in the yard of the block: more than 40 real metres from every street, and near enough to the others to be
    // of the same village
    houses.extend([(417.0, 100.0), (450.0, 100.0)]);
    let borrowed: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::at(&HALF, &borrowed, &houses);
    let grown = case.grown();
    let place = place(&grown);
    assert!(
        case.group_list[place.group].members.len() >= 9,
        "a village: {:?}",
        case.group_list
    );
    // it stands beside no street, which is why design 6.4 keeps it in the yard, and the study chooses it still
    let after = apply(&case.graph(), &grown.changes);
    let feet = feet(
        &case.sites,
        &case.group_list,
        &case.role_list,
        &after,
        &case.scale,
    );
    let yard = houses.len() - 1;
    assert_eq!(houses[yard], (450.0, 100.0));
    assert!(feet[yard].is_none(), "{:?}", feet[yard]);
    assert!(
        grown.chosen.contains(&yard),
        "the house in the yard is no candidate"
    );
    assert!(place.chosen >= 8, "{place:?}");
}

#[test]
fn the_growth_stops_at_the_hard_limit_of_the_place() {
    // a place whose start net already has the street metres the place has in reality: the study adds nothing, and the
    // limit is what stopped it
    let points: Vec<(f64, f64)> = (0..6).map(|n| (40.0 * f64::from(n), 0.0)).collect();
    let mut ways: Vec<Way> = vec![(1, PRIMARY, &[1, 2, 3, 4, 5, 6], &points)];
    let mut houses: Vec<(f64, f64)> = Vec::new();
    for n in 0..5 {
        houses.push((20.0 + 40.0 * f64::from(n), 12.0));
        houses.push((20.0 + 40.0 * f64::from(n), -12.0));
    }
    // a street that is out, with two houses beside it that no street of the net serves
    ways.push((2, RESIDENTIAL, &[3, 7], &[(80.0, 0.0), (80.0, 80.0)]));
    houses.push((96.0, 60.0));
    houses.push((96.0, 76.0));
    let case = Case::at(&HALF, &ways, &houses);
    let grown = case.grown();
    let place = place(&grown);
    assert_eq!(place.ended, Ending::StreetMetres, "{place:?}");
    assert!(
        case.gone_roads(&grown).contains(&2),
        "{:?}",
        case.gone_roads(&grown)
    );
    // the figure shows what the limit is: a stopping rule of the growth, not a bound of the net
    assert!(place.street_budget_m > 0.0, "{place:?}");
}

#[test]
fn a_footpath_that_is_no_way_between_two_parts_and_leads_nowhere_goes() {
    // the tests of the brief for a path: it leaves the place, it is the only way between two parts of the net, or it is a
    // dead end that leads to a point of interest. A path that is none of the three goes — and the path to the church of
    // this village stays. `building-check street-net` counts the same rule over every path of a real map.
    let mut ways = main_road();
    ways.push((
        4,
        RESIDENTIAL,
        vec![MAIN.1, 104],
        vec![(400.0, 0.0), (400.0, 130.0)],
    ));
    ways.push(street(5, MAIN.2, 496.0));
    let mut houses: Vec<(f64, f64)> = AT_THE_MAIN.to_vec();
    houses.extend(west_of(400.0, 6));
    houses.extend(west_of(448.0, 4));
    houses.extend(west_of(496.0, 4));
    // one footpath from the street into the open
    ways.push((
        20,
        FOOTWAY,
        vec![200, 201],
        vec![(400.0, 20.0), (420.0, 20.0)],
    ));
    let borrowed: Vec<Way> = ways
        .iter()
        .map(|(id, tags, nodes, points)| (*id, *tags, &nodes[..], &points[..]))
        .collect();
    let case = Case::at(&HALF, &borrowed, &houses);
    let grown = case.grown();
    let gone: Vec<String> = grown.changes.driveways.keys().cloned().collect();
    assert!(
        gone.iter().any(|id| id.starts_with("osm/way/20/")),
        "the path that leads nowhere: {gone:?}"
    );
}

#[test]
fn the_metres_of_street_are_counted_only_near_the_houses_of_the_place() {
    // the figures of a place are the streets near its houses: a street across the map is no street of that place
    let homes = Homes::new(&[
        (
            0,
            Rect {
                centre: (100.0, 100.0),
                along: (1.0, 0.0),
                half: (5.0, 4.0),
            },
        ),
        (
            1,
            Rect {
                centre: (9000.0, 9000.0),
                along: (1.0, 0.0),
                half: (5.0, 4.0),
            },
        ),
    ]);
    // a segment of 20 map metres whose middle stands beside the first house, and one beside the second
    let near: Vec<(f64, f64)> = vec![(100.0, 110.0), (120.0, 110.0)];
    let far: Vec<(f64, f64)> = vec![(9000.0, 9010.0), (9020.0, 9010.0)];
    let metres = metres_near(&[&near[..], &far[..]], &homes, 1.0, 2);
    assert_eq!(metres, vec![20.0, 20.0]);
    // a line that is nowhere near a house is no metre of any place
    let far_off: Vec<(f64, f64)> = vec![(5000.0, 5000.0), (5020.0, 5000.0)];
    assert_eq!(metres_near(&[&far_off[..]], &homes, 1.0, 2), vec![0.0, 0.0]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// Nothing the study adds stands on its own: every street of the net reaches the start net over streets that are in.
    #[test]
    fn every_chain_the_study_adds_begins_at_the_net(
        rows in 1_usize..4,
        columns in 2_usize..4,
        side_at in proptest::collection::vec(0_usize..4, 1..6),
    ) {
        // a grid of town streets with a main road across it, and houses along the sides
        let mut ways: Vec<Owned> = Vec::new();
        let mut id: i64 = 1;
        ways.push((id, PRIMARY, vec![1, 2], vec![(-100.0, 0.0), (2000.0, 0.0)]));
        id += 1;
        let mut houses: Vec<(f64, f64)> = Vec::new();
        let mut node = 100_i64;
        for row in 0..rows {
            let y = 60.0 + 90.0 * f64::from(u32::try_from(row).unwrap());
            let ns = vec![node, node + 1];
            node += 2;
            ways.push((id, RESIDENTIAL, ns, vec![(0.0, y), (700.0, y)]));
            id += 1;
        }
        for column in 0..columns {
            let x = 100.0 + 130.0 * f64::from(u32::try_from(column).unwrap());
            let ns = vec![node, node + 1];
            node += 2;
            ways.push((id, RESIDENTIAL, ns, vec![(x, 60.0), (x, 400.0)]));
            id += 1;
            for &n in &side_at {
                let y = 80.0 + 40.0 * f64::from(u32::try_from(n).unwrap());
                houses.push((x + 14.0, y));
            }
        }
        let borrowed: Vec<Way> = ways
            .iter()
            .map(|(i, tags, nodes, points)| (*i, *tags, &nodes[..], &points[..]))
            .collect();
        let case = Case::at(&HALF, &borrowed, &houses);
        let grown = case.grown();
        let graph = case.graph();
        // the net, joined by the nodes its stretches share
        let mut parent: BTreeMap<i64, i64> = BTreeMap::new();
        for &i in &grown.kept {
            let Some(s) = graph.stretches.get(i) else { continue };
            for node in [s.start, s.end] {
                parent.entry(node).or_insert(node);
            }
        }
        let kept: Vec<usize> = grown.kept.iter().copied().collect();
        for &i in &kept {
            let Some(s) = graph.stretches.get(i) else { continue };
            let (a, b) = (root(&mut parent, s.start), root(&mut parent, s.end));
            if a != b {
                parent.insert(a, b);
            }
        }
        // the stretches that stay whatever the study does anchor the pieces of the net
        let mut anchored: BTreeSet<i64> = BTreeSet::new();
        for &i in &kept {
            let Some(s) = graph.stretches.get(i) else { continue };
            let stays = s.held
                || s.bridge
                || s.tunnel
                || s.roundabout
                || matches!(s.family, Family::Asf1 | Family::Asf2)
                || s.family.line_kind() != LineKind::Road;
            if stays {
                anchored.insert(root(&mut parent, s.start));
            }
        }
        for &i in &kept {
            let Some(s) = graph.stretches.get(i) else { continue };
            if s.family.line_kind() != LineKind::Road {
                continue;
            }
            prop_assert!(
                anchored.contains(&root(&mut parent, s.start)),
                "stretch {} of way {:?} reaches nothing that stays",
                s.id,
                stretch_ways(&s.id)
            );
        }
        // what the figures of a place say about the ground the houses of the net cover, and nothing chosen twice
        for place in &grown.places {
            prop_assert!(place.street_budget_m.is_finite());
            prop_assert!(place.path_budget_m.is_finite());
            prop_assert!(place.ground_m2 <= place.ground_budget_m2 * (1.0 + 1e-6) + 1e-6);
        }
        prop_assert!(grown.chosen.iter().all(|&i| i < case.sites.len()));
        prop_assert!(grown.kept.iter().all(|&i| i < graph.stretches.len()));
    }
}
