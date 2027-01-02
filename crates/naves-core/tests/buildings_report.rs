// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `buildings` section of `build/report.json` (design 6.10): the counts that have to add up, the zeros of a build
//! with nothing to build, the percentiles of a few buildings, and the roads the plan changed with what the walls made
//! of the driveways.
//!
//! The plan and what stands are made here by hand, so that a number can be asked for exactly.

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "test code; failing loudly is the point"
)]

use std::collections::BTreeMap;

use naves_core::buildings::network::{Extent, RoadChanges, RoadRule, StretchChange, WallCuts};
use naves_core::buildings::report::{Earth, GroupCounts, Model};
use naves_core::buildings::{
    BuildingId, BuildingPlan, BuildingReport, Category, Chosen, DropReason, EarthReport, Group,
    GroupKind, PlacedBuilding, ReportInput, Role, Site, SkippedSites, report,
};
use naves_core::features::{Feature, FeatureKind, Source, classify};
use naves_core::flat::Point;
use naves_core::roadnet::{RoadGraph, build_graph, polyline_length};

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{site, tags_of};

const HOUSE: &[(&str, &str)] = &[("building", "yes")];

/// A building that stands at `at`, slot `slot` of `id`, `moved_m` from its wish.
fn placed(id: BuildingId, slot: u32, at: Point, model: &str, moved_m: f64) -> PlacedBuilding {
    let (a, b) = (5.0, 3.0);
    let (x, y) = at;
    PlacedBuilding {
        id,
        slot,
        model: model.to_string(),
        at,
        yaw: 0.0,
        zero_m: 100.0,
        moved_m,
        gap_m: 0.1,
        step_m: 0.2,
        by_user: false,
        outline: vec![
            (x - a, y - b),
            (x + a, y - b),
            (x + a, y + b),
            (x - a, y + b),
        ],
        fronts: Vec::new(),
        height_m: 6.0,
    }
}

/// One chosen building of `site` among the sites, of `group`.
fn chosen(site: usize, group: usize) -> Chosen<'static> {
    Chosen {
        site,
        group,
        role: Role::Main,
        category: Category::House,
        built: None,
        put: None,
    }
}

/// A group of `kind` with the members at their places among all sites.
fn group(kind: GroupKind, members: Vec<usize>) -> Group {
    Group { kind, members }
}

/// A road of way `way` from west to east, and the graph of it.
fn road(way: i64) -> (Feature, RoadGraph) {
    let points = vec![(0.0, 100.0), (200.0, 100.0)];
    let nodes = vec![way * 100, way * 100 + 1];
    let feature = Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: classify(&tags_of(&[("highway", "service")])).expect("a road"),
        points,
        nodes,
    };
    let graph = build_graph(std::slice::from_ref(&feature));
    (feature, graph)
}

/// A painted driveway `id` of `points`, in metres.
fn driveway(id: &str, points: &[(f64, f64)]) -> Feature {
    Feature {
        id: id.to_string(),
        way_id: 11,
        source: Source::Osm,
        kind: FeatureKind::Path {
            width_m: 3.0,
            street: true,
            trackbed: false,
            paving: None,
        },
        points: points.to_vec(),
        nodes: vec![1, 2],
    }
}

/// What a test hands to [`report`], kept apart so that the plan can be borrowed without moving it.
struct Bed {
    plan: BuildingPlan<'static>,
    sites: Vec<Site>,
    features: Vec<Feature>,
    graph: RoadGraph,
    buildings: Vec<PlacedBuilding>,
    dropped: Vec<(BuildingId, DropReason)>,
    earth: EarthReport,
    pads: BTreeMap<BuildingId, f64>,
    skipped: SkippedSites,
    user_only: usize,
    walls: WallCuts,
}

impl Bed {
    /// A bed with nothing in it: a build with nothing to build.
    fn new() -> Bed {
        Bed {
            plan: BuildingPlan {
                chosen: Vec::new(),
                groups: Vec::new(),
                changes: RoadChanges::default(),
                dropped: Vec::new(),
                roles: Vec::new(),
                categories: Vec::new(),
                suits: Vec::new(),
                feet: Vec::new(),
                side_len_m: BTreeMap::new(),
                raised: 0,
                reserve: Vec::new(),
                streets: Vec::new(),
                varied: 0,
            },
            sites: Vec::new(),
            features: Vec::new(),
            graph: build_graph(&[]),
            buildings: Vec::new(),
            dropped: Vec::new(),
            earth: EarthReport::default(),
            pads: BTreeMap::new(),
            skipped: SkippedSites::default(),
            user_only: 0,
            walls: WallCuts::default(),
        }
    }

    /// The sections of the bed, with the plan as it is.
    fn report(&self) -> BuildingReport {
        report(&ReportInput {
            plan: Some(&self.plan),
            buildings: &self.buildings,
            dropped: &self.dropped,
            earth: self.earth,
            pads: &self.pads,
            sites: &self.sites,
            skipped: self.skipped,
            user_only: self.user_only,
            features: &self.features,
            graph: &self.graph,
            walls: self.walls,
        })
    }

    /// The section of a build the stage had nothing to do in: no plan at all.
    fn without_a_plan(&self) -> BuildingReport {
        report(&ReportInput {
            plan: None,
            buildings: &[],
            dropped: &[],
            earth: EarthReport::default(),
            pads: &BTreeMap::new(),
            sites: &[],
            skipped: SkippedSites::default(),
            user_only: 0,
            features: &[],
            graph: &self.graph,
            walls: WallCuts::default(),
        })
    }
}

/// The counts of a kind of group, for a test that reads them.
fn of(report: &BuildingReport, kind: GroupKind) -> &GroupCounts {
    match kind {
        GroupKind::Single => &report.groups.single,
        GroupKind::Farm => &report.groups.farm,
        GroupKind::Village => &report.groups.village,
        GroupKind::Town => &report.groups.town,
    }
}

/// The four kinds of group, in the order of the report.
const KINDS: [GroupKind; 4] = [
    GroupKind::Single,
    GroupKind::Farm,
    GroupKind::Village,
    GroupKind::Town,
];

#[test]
fn nothing_to_build_gives_zeros() {
    let section = Bed::new().report();
    assert_eq!(section.read, 0);
    assert_eq!(section.placed, 0);
    assert_eq!(section.dropped, 0);
    assert_eq!(section.user_only, 0);
    assert_eq!(section.landmarks_dropped, []);
    assert_eq!(section.dropped_buildings, []);
    assert_eq!(section.models, []);
    assert!(section.roads.is_empty());
    assert_eq!(section.moved.median_m, 0.0);
    assert_eq!(section.moved.p95_m, 0.0);
    assert_eq!(section.moved.largest_m, 0.0);
    assert_eq!(section.gap_m.id, None);
    assert_eq!(section.step_m.id, None);
    assert_eq!(section.earth.pads, 0);
    assert_eq!(section.driveways.kept, 0);
    for kind in KINDS {
        let counts = of(&section, kind);
        assert_eq!(counts.groups, 0);
        assert_eq!(counts.read, 0);
        assert_eq!(counts.placed, 0);
        // every reason is there, also those with 0
        assert_eq!(counts.dropped.len(), DropReason::ALL.len());
        assert!(counts.dropped.values().all(|&n| n == 0), "{counts:?}");
    }
    assert_eq!(section, BuildingReport::default());
}

#[test]
fn a_build_with_nothing_to_build_has_its_section_all_the_same() {
    // the stage was on and had nothing to build: no plan, nothing standing
    let section = Bed::new().without_a_plan();
    assert_eq!(section, BuildingReport::default());
}

#[test]
fn the_counts_of_a_mixed_plan_add_up() {
    // a single house, a farm of one, a village of one that is not built yet, one the user deleted, and a palace of two
    // parts: five buildings of OpenStreetMap
    let mut bed = Bed::new();
    bed.sites = vec![
        site(1, (100.0, 100.0), 10.0, 8.0, HOUSE),
        site(2, (300.0, 100.0), 10.0, 8.0, HOUSE),
        site(3, (500.0, 100.0), 10.0, 8.0, HOUSE),
        site(4, (700.0, 100.0), 10.0, 8.0, HOUSE),
        site(5, (900.0, 100.0), 30.0, 8.0, HOUSE),
    ];
    bed.plan.roles = vec![Role::Main; 5];
    bed.plan.categories = vec![Some(Category::House); 5];
    bed.plan.chosen = vec![Some(chosen(0, 0)), None, None, None, Some(chosen(4, 0))];
    bed.plan.groups = vec![
        group(GroupKind::Farm, vec![1]),
        group(GroupKind::Village, vec![2]),
    ];
    bed.dropped = vec![
        (BuildingId::Way(2), DropReason::NoRoom),
        (BuildingId::Way(3), DropReason::Density),
        (BuildingId::Way(4), DropReason::UserDeleted),
    ];
    bed.plan.dropped = bed.dropped.clone();
    bed.buildings = vec![
        placed(BuildingId::Way(1), 0, (100.0, 100.0), "house.p3d", 0.0),
        placed(BuildingId::Way(5), 0, (900.0, 100.0), "palace_a.p3d", 2.0),
        placed(BuildingId::Way(5), 1, (930.0, 100.0), "palace_b.p3d", 2.0),
    ];
    bed.earth = EarthReport {
        pads: 2,
        cut_m3: 12.345,
        fill_m3: 4.5,
        worst_m: 1.234,
    };
    bed.skipped = SkippedSites {
        small: 3,
        kind: 2,
        broken: 1,
        outside: 4,
        double: 5,
    };
    bed.user_only = 1;
    let section = bed.report();
    // five buildings, two of them standing (the palace once)
    assert_eq!(section.read, 5);
    assert_eq!(section.placed, 2);
    assert_eq!(section.dropped, 3);
    assert_eq!(section.user_only, 1);
    // single: 1, 4 and 5; the farm: 2; the village: 3
    let single = of(&section, GroupKind::Single);
    assert_eq!(single.read, 3);
    assert_eq!(single.chosen, 2);
    assert_eq!(single.placed, 2);
    assert_eq!(single.dropped.get("user_deleted"), Some(&1));
    let farm = of(&section, GroupKind::Farm);
    assert_eq!(farm.groups, 1);
    assert_eq!(farm.read, 1);
    assert_eq!(farm.chosen, 0, "the farm building is dropped");
    assert_eq!(farm.placed, 0);
    assert_eq!(farm.dropped.get("no_room"), Some(&1));
    let village = of(&section, GroupKind::Village);
    assert_eq!(village.read, 1);
    assert_eq!(village.placed, 0);
    assert_eq!(village.dropped.get("density"), Some(&1));
    assert_eq!(of(&section, GroupKind::Town).read, 0);
    // read = placed + dropped, for every kind and in total
    for kind in KINDS {
        let counts = of(&section, kind);
        assert_eq!(
            counts.read,
            counts.placed + counts.dropped.values().sum::<usize>(),
            "{kind:?} does not add up: {counts:?}"
        );
    }
    assert_eq!(section.read, section.placed + section.dropped);
    // the list the user copies an id from: every building that does not stand
    let ids: Vec<&str> = section
        .dropped_buildings
        .iter()
        .map(|dropped| dropped.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["way/2", "way/3", "way/4"],
        "{:?}",
        section.dropped_buildings
    );
    assert_eq!(section.dropped_buildings[0].kind, "farm");
    assert_eq!(section.dropped_buildings[1].reason, "density");
    assert_eq!(section.dropped_buildings[2].reason, "user_deleted");
    // the earth, rounded to two digits
    assert_eq!(
        Earth {
            pads: section.earth.pads,
            near_limit: section.earth.near_limit,
            cut_m3: section.earth.cut_m3,
            fill_m3: section.earth.fill_m3,
            worst_m: section.earth.worst_m,
        },
        Earth {
            pads: 2,
            // no reading of the ground the pads moved is given: none of them is near its limit
            near_limit: 0,
            cut_m3: 12.35,
            fill_m3: 4.5,
            worst_m: 1.23,
        }
    );
    assert_eq!(section.skipped.small, 3);
    assert_eq!(section.skipped.double, 5);
    // each part of a building is a model used
    assert_eq!(
        section.models,
        [
            Model {
                path: "house.p3d".to_string(),
                count: 1
            },
            Model {
                path: "palace_a.p3d".to_string(),
                count: 1
            },
            Model {
                path: "palace_b.p3d".to_string(),
                count: 1
            },
        ]
    );
    // only the palace stands more than a metre from its wish, and its two parts count once
    assert_eq!(section.moved.over_1_m, 1);
    assert_eq!(section.moved.largest_m, 2.0);
    assert_eq!(section.gap_m.id.as_deref(), Some("way/1"));
    assert_eq!(section.step_m.id.as_deref(), Some("way/1"));
}

#[test]
fn the_pads_near_their_limit_are_counted_beside_the_findings() {
    // MOVE_MAX_M is 2.5 m and MOVE_MAX_LANDMARK_M is 4.0 m: near the limit is more than 0.5 m below it
    let mut bed = Bed::new();
    bed.sites = vec![
        site(1, (100.0, 100.0), 10.0, 8.0, HOUSE),
        site(2, (300.0, 100.0), 10.0, 8.0, HOUSE),
        site(3, (500.0, 100.0), 10.0, 8.0, HOUSE),
        site(4, (700.0, 100.0), 10.0, 8.0, HOUSE),
    ];
    bed.plan.roles = vec![Role::Main, Role::Main, Role::Landmark, Role::Main];
    bed.plan.categories = vec![Some(Category::House); 4];
    bed.buildings = vec![
        placed(BuildingId::Way(1), 0, (100.0, 100.0), "house.p3d", 0.0),
        placed(BuildingId::Way(2), 0, (300.0, 100.0), "house.p3d", 0.0),
        placed(BuildingId::Way(3), 0, (500.0, 100.0), "church.p3d", 0.0),
        placed(BuildingId::Way(4), 0, (700.0, 100.0), "house.p3d", 0.0),
    ];
    bed.pads = BTreeMap::from([
        // told as a finding: 10 cm or less below the limit of 2.5 m
        (BuildingId::Way(1), 2.45),
        // shaped up to its limit, and no finding: 2.1 m of 2.5 m
        (BuildingId::Way(2), 2.1),
        // a landmark, near its own limit of 4.0 m
        (BuildingId::Way(3), 3.6),
        // 2.0 m of 2.5 m is not near the limit
        (BuildingId::Way(4), 2.0),
    ]);
    let section = bed.report();
    assert_eq!(section.earth.near_limit, 3);
}

#[test]
fn a_landmark_with_a_name_is_listed_with_it() {
    let mut bed = Bed::new();
    bed.sites = vec![site(
        7,
        (100.0, 100.0),
        10.0,
        8.0,
        &[("building", "church"), ("name", "St. Peter")],
    )];
    bed.plan.roles = vec![Role::Landmark];
    bed.plan.categories = vec![Some(Category::Church)];
    bed.dropped = vec![(BuildingId::Way(7), DropReason::NoHeight)];
    bed.plan.dropped = bed.dropped.clone();
    let section = bed.report();
    assert_eq!(section.landmarks_dropped.len(), 1);
    let landmark = &section.landmarks_dropped[0];
    assert_eq!(landmark.id, "way/7");
    assert_eq!(landmark.name.as_deref(), Some("St. Peter"));
    assert_eq!(landmark.reason, "no_height");
}

#[test]
fn the_percentiles_of_one_and_two_buildings() {
    let mut bed = Bed::new();
    bed.sites = vec![
        site(1, (100.0, 100.0), 10.0, 8.0, HOUSE),
        site(2, (300.0, 100.0), 10.0, 8.0, HOUSE),
    ];
    bed.plan.chosen = vec![Some(chosen(0, 0)), Some(chosen(1, 0))];
    bed.plan.roles = vec![Role::Main; 2];
    bed.plan.categories = vec![Some(Category::House); 2];
    // one building, 3 m from its wish
    bed.buildings = vec![placed(BuildingId::Way(1), 0, (100.0, 100.0), "a.p3d", 3.0)];
    let one = bed.report();
    assert_eq!(one.moved.over_1_m, 1);
    assert_eq!(one.moved.median_m, 3.0);
    assert_eq!(one.moved.p95_m, 3.0);
    assert_eq!(one.moved.largest_m, 3.0);
    // two buildings: half a metre and two metres
    bed.buildings = vec![
        placed(BuildingId::Way(1), 0, (100.0, 100.0), "a.p3d", 0.5),
        placed(BuildingId::Way(2), 0, (300.0, 100.0), "b.p3d", 2.0),
    ];
    let two = bed.report();
    assert_eq!(two.moved.over_1_m, 1);
    // the nearest rank of two values: the lower is the median, the higher the 95th percentile
    assert_eq!(two.moved.median_m, 0.5);
    assert_eq!(two.moved.p95_m, 2.0);
    assert_eq!(two.moved.largest_m, 2.0);
}

#[test]
fn the_roads_and_the_driveways_of_the_plan() {
    let mut bed = Bed::new();
    let (road_feature, graph) = road(1);
    let stretch = graph.stretches[0].id.clone();
    bed.graph = graph;
    let kept = driveway("osm/way/11/0", &[(10.0, 10.0), (10.0, 30.0)]);
    let cut = driveway("osm/way/12/0", &[(20.0, 10.0), (20.0, 110.0)]);
    let removed = driveway("osm/way/13/0", &[(30.0, 10.0), (30.0, 20.0)]);
    bed.plan.changes.stretches.insert(
        stretch.clone(),
        StretchChange {
            gravel: Some(RoadRule::FarmRoad),
            extent: Some((
                RoadRule::ServiceRoad,
                Extent::Cut {
                    from_m: 10.0,
                    to_m: 40.0,
                },
            )),
            grey: vec![(50.0, 70.0)],
        },
    );
    bed.plan.changes.driveways.insert(
        cut.id.clone(),
        Extent::Cut {
            from_m: 0.0,
            to_m: 50.0,
        },
    );
    bed.plan
        .changes
        .driveways
        .insert(removed.id.clone(), Extent::Remove);
    bed.features = vec![road_feature, kept.clone(), cut, removed];
    bed.walls = WallCuts { cut: 2, gone: 1 };
    let section = bed.report();
    // the stretch turns gravel and is cut as well: only the 30 m from 10 to 40 stay, and the gravel is laid on them,
    // not on the whole stretch
    assert_eq!(section.roads.get("farm_road"), Some(&30.0));
    assert_eq!(section.roads.get("service_road"), Some(&30.0));
    assert_eq!(section.roads.get("grey_road"), Some(&20.0));
    // the driveways: one kept, one cut, one removed, and what the walls made of them
    assert_eq!(section.driveways.kept, 1);
    assert_eq!(
        section.driveways.kept_m,
        polyline_length(&bed.features[1].points)
    );
    assert_eq!(section.driveways.cut, 1);
    assert_eq!(section.driveways.cut_m, 50.0);
    assert_eq!(section.driveways.removed, 1);
    assert_eq!(section.driveways.at_wall, 2);
    assert_eq!(section.driveways.gone_at_wall, 1);
}

#[test]
fn a_stretch_that_turns_gravel_and_goes_lays_no_gravel() {
    let mut bed = Bed::new();
    let (road_feature, graph) = road(1);
    let stretch = graph.stretches[0].id.clone();
    let length = polyline_length(&graph.stretches[0].points);
    bed.graph = graph;
    bed.plan.changes.stretches.insert(
        stretch,
        StretchChange {
            gravel: Some(RoadRule::FarmRoad),
            extent: Some((RoadRule::ServiceRoad, Extent::Remove)),
            grey: Vec::new(),
        },
    );
    bed.features = vec![road_feature];
    let section = bed.report();
    // nothing of it stays, so no gravel is laid on it
    assert_eq!(section.roads.get("farm_road"), None, "{:?}", section.roads);
    assert_eq!(section.roads.get("service_road"), Some(&length));
}

#[test]
fn the_list_of_dropped_buildings_is_in_the_order_of_the_ids() {
    let mut bed = Bed::new();
    bed.sites = (1..=4)
        .map(|n| {
            site(
                n,
                (
                    100.0 * f64::from(i32::try_from(n).expect("a small id")),
                    100.0,
                ),
                10.0,
                8.0,
                HOUSE,
            )
        })
        .collect();
    bed.plan.roles = vec![Role::Main; 4];
    bed.plan.categories = vec![Some(Category::House); 4];
    bed.dropped = vec![
        (BuildingId::Relation(3), DropReason::NoRoom),
        (BuildingId::Way(4), DropReason::Density),
        (BuildingId::Way(1), DropReason::NoRoom),
        (BuildingId::Way(2), DropReason::NoModel),
    ];
    bed.plan.dropped = bed.dropped.clone();
    let section = bed.report();
    let ids: Vec<&str> = section
        .dropped_buildings
        .iter()
        .map(|dropped| dropped.id.as_str())
        .collect();
    assert_eq!(ids, ["way/1", "way/2", "way/4", "relation/3"], "{ids:?}");
}
