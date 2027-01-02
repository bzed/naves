// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading and grouping the buildings of OpenStreetMap, and which model each gets (design 6.1 to 6.5 of the
//! buildings).
//!
//! Positions in these tests are real metres east and north of the middle of the map.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unused_self,
    reason = "test helpers of one map may panic and need no own state"
)]

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::network::{Extent, StreetClass, apply, street_classes};
use naves_core::buildings::{
    BUILDING_PRESET, BuildingId, BuildingModel, BuildingPlan, Built, Category, DropReason, Foot,
    GAP_M, GROUP_M, Group, GroupKind, Landuse, ModelSet, PalaceSize, Part, PlanInput, Purpose,
    ReadSites, Role, SideId, Site, SkippedSites, Standing, Style, Suits, UserSite, UserSites,
    apart_m, built_up_m2, category, feet, groups, groups_at, neighbours, palace, plan, provisional,
    read_sites, roles, shorter, side_lengths, smaller, smaller_palace, stand_ins, touching,
    user_sites, vary, whole,
};
use naves_core::climate::Climate;
use naves_core::features::{Feature, Source, classify};
use naves_core::flat::{Point, Rect};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{OrphanedEdit, Override, PinnedEdit};
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::{BuildingSettings, Project, Scale};
use naves_core::roadnet::{RoadGraph, build_graph, polyline_length, stretch_ways};
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use proptest::prelude::*;

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{model, site, tags_of};

struct Map {
    project: Project,
    frame: MapGeo,
    osm: OsmData,
    next: i64,
}

impl Map {
    fn new(scale: f64) -> Map {
        let mut project = Project::new("Test", 47.5, 12.9, 8192.0);
        project.scale.horizontal = scale;
        let frame = MapGeo::new(&project).expect("frame");
        Map {
            project,
            frame,
            osm: OsmData::default(),
            next: 1000,
        }
    }

    fn scale(&self) -> &Scale {
        &self.project.scale
    }

    fn node(&mut self, (east, north): (f64, f64), tags: &[(&str, &str)]) -> i64 {
        let half = self.frame.map_size_m() / 2.0;
        let h = self.project.scale.horizontal;
        let (lat, lon) = self
            .frame
            .to_geo(half + east * h, half + north * h)
            .expect("on the globe");
        self.next += 1;
        let id = self.next;
        self.osm.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: tags_of(tags),
            },
        );
        id
    }

    fn ring(&mut self, points: &[(f64, f64)]) -> Vec<i64> {
        let mut ids: Vec<i64> = points.iter().map(|&p| self.node(p, &[])).collect();
        ids.extend(ids.first().copied());
        ids
    }

    fn way_of(&mut self, id: i64, nodes: Vec<i64>, tags: &[(&str, &str)]) {
        self.osm.ways.insert(
            id,
            Way {
                id,
                nodes,
                tags: tags_of(tags),
            },
        );
    }

    fn way(&mut self, id: i64, points: &[(f64, f64)], tags: &[(&str, &str)]) {
        let nodes = self.ring(points);
        self.way_of(id, nodes, tags);
    }

    /// A rectangle of `width` east-west and `depth` north-south around `at`.
    fn house(&mut self, id: i64, at: (f64, f64), width: f64, depth: f64, tags: &[(&str, &str)]) {
        self.way(id, &rect(at, width, depth), tags);
    }

    fn relation(&mut self, id: i64, outer: i64, inner: Option<i64>, tags: &[(&str, &str)]) {
        let mut members = vec![Member {
            kind: MemberType::Way,
            id: outer,
            role: "outer".to_string(),
        }];
        members.extend(inner.map(|id| Member {
            kind: MemberType::Way,
            id,
            role: "inner".to_string(),
        }));
        let mut tags = tags_of(tags);
        tags.insert("type".to_string(), "multipolygon".to_string());
        self.osm
            .relations
            .insert(id, Relation { id, members, tags });
    }

    fn members(&mut self, id: i64, members: &[(i64, &str)], tags: &[(&str, &str)]) {
        let members = members
            .iter()
            .map(|&(id, role)| Member {
                kind: MemberType::Way,
                id,
                role: role.to_string(),
            })
            .collect();
        let mut tags = tags_of(tags);
        tags.insert("type".to_string(), "multipolygon".to_string());
        self.osm
            .relations
            .insert(id, Relation { id, members, tags });
    }

    fn read(&self) -> ReadSites {
        read_sites(&self.osm, &self.frame, self.scale())
    }
}

fn rect((x, y): (f64, f64), width: f64, depth: f64) -> Vec<(f64, f64)> {
    let (w, d) = (width / 2.0, depth / 2.0);
    vec![
        (x - w, y - d),
        (x + w, y - d),
        (x + w, y + d),
        (x - w, y + d),
    ]
}

const HOUSE: &[(&str, &str)] = &[("building", "yes")];
const SHED: &[(&str, &str)] = &[("building", "shed")];

fn ids(read: &ReadSites) -> Vec<BuildingId> {
    read.sites.iter().map(|s| s.id).collect()
}

/// The kinds of the groups of `count` houses in a row, 40 m apart from centre to centre.
fn row_kinds(count: i64, scale: f64) -> Vec<(GroupKind, usize)> {
    let mut map = Map::new(scale);
    for i in 0..count {
        let east = -1500.0 + 40.0 * f64::from(u32::try_from(i).unwrap());
        map.house(i + 1, (east, 0.0), 10.0, 8.0, HOUSE);
    }
    let read = map.read();
    groups(&read.sites, map.scale())
        .iter()
        .map(|g| (g.kind, g.members.len()))
        .collect()
}

#[test]
fn the_borders_of_the_group_sizes() {
    for (count, kind) in [
        (1, GroupKind::Single),
        (2, GroupKind::Single),
        (3, GroupKind::Farm),
        (8, GroupKind::Farm),
        (9, GroupKind::Village),
        (60, GroupKind::Village),
        (61, GroupKind::Town),
    ] {
        let n = usize::try_from(count).unwrap();
        assert_eq!(row_kinds(count, 0.5), [(kind, n)], "{count} buildings");
    }
}

#[test]
fn centres_within_51_m_real_make_a_group() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (50.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(3, (104.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let found = groups(&read.sites, map.scale());
    assert_eq!(
        found.iter().map(|g| g.members.clone()).collect::<Vec<_>>(),
        [vec![0, 1], vec![2]]
    );
}

#[test]
fn a_chain_across_the_cells_of_the_search_is_one_group() {
    let mut map = Map::new(1.0);
    for i in 0..20_i32 {
        let at = f64::from(i) * 38.0;
        map.house(i64::from(i) + 1, (at, at * 0.5), 10.0, 8.0, HOUSE);
    }
    let read = map.read();
    assert_eq!(groups(&read.sites, map.scale()).len(), 1);
}

#[test]
fn the_group_does_not_depend_on_the_scale() {
    for scale in [2.0, 1.0, 0.5, 1.0 / 3.0] {
        assert_eq!(row_kinds(9, scale), [(GroupKind::Village, 9)], "{scale}");
        let mut map = Map::new(scale);
        map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(2, (57.0, 0.0), 10.0, 8.0, HOUSE);
        let read = map.read();
        assert_eq!(groups(&read.sites, map.scale()).len(), 2, "{scale}");
    }
}

#[test]
fn an_l_shaped_house_keeps_its_area() {
    let mut map = Map::new(0.5);
    map.way(
        1,
        &[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 8.0),
            (8.0, 8.0),
            (8.0, 16.0),
            (0.0, 16.0),
        ],
        HOUSE,
    );
    let read = map.read();
    let site = read.sites.first().expect("a site");
    assert!((site.area_m2 - 224.0).abs() < 0.5, "{}", site.area_m2);
    let (long, short) = site.rect.half;
    assert!((4.0 * long * short - 224.0).abs() < 0.5);
    // the box is 20 by 16, the sides are shrunk evenly
    assert!((long / short - 1.25).abs() < 0.01);
    // the centre is in map metres
    let half = map.frame.map_size_m() / 2.0;
    assert!((site.rect.centre.0 - (half + 5.0)).abs() < 0.2);
    assert!((site.rect.centre.1 - (half + 4.0)).abs() < 0.2);
}

#[test]
fn a_roof_and_a_shed_of_11_m2_are_left_out() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, &[("building", "roof")]);
    map.house(2, (100.0, 0.0), 11.0, 1.0, &[("building", "shed")]);
    for (i, value) in ["ruins", "carport", "service", "construction", "no"]
        .into_iter()
        .enumerate()
    {
        let i = u32::try_from(i).unwrap();
        map.house(
            i64::from(i) + 10,
            (200.0 + 50.0 * f64::from(i), 0.0),
            10.0,
            8.0,
            &[("building", value)],
        );
    }
    map.house(3, (-100.0, 0.0), 4.0, 3.1, &[("building", "shed")]);
    // a part without a building is none
    map.house(4, (-200.0, 0.0), 10.0, 8.0, &[("building:part", "yes")]);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(3)]);
    assert_eq!(read.skipped.kind, 6);
    assert_eq!(read.skipped.small, 1);
}

#[test]
fn broken_rings_are_counted_and_the_rest_is_read() {
    let mut map = Map::new(0.5);
    // a bow tie
    map.way(
        1,
        &[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)],
        HOUSE,
    );
    // no area
    map.way(2, &[(100.0, 0.0), (110.0, 0.0), (120.0, 0.0)], HOUSE);
    // not closed
    let open: Vec<i64> = rect((200.0, 0.0), 10.0, 8.0)
        .into_iter()
        .map(|p| map.node(p, &[]))
        .collect();
    map.way_of(3, open, HOUSE);
    // a node is missing
    let mut torn = map.ring(&rect((300.0, 0.0), 10.0, 8.0));
    torn.insert(1, 999_999);
    map.way_of(4, torn, HOUSE);
    // coordinates that are no place
    for (way, value) in [(5, f64::NAN), (6, 1e300), (7, f64::INFINITY)] {
        let ring = map.ring(&rect((400.0, 0.0), 10.0, 8.0));
        let node = map.osm.nodes.get_mut(&ring[1]).unwrap();
        node.lat = value;
        map.way_of(way, ring, HOUSE);
    }
    // two nodes only, and a relation without ways
    map.way_of(8, vec![1, 2], HOUSE);
    map.relation(9, 123_456, None, HOUSE);
    // far too many corners
    let many: Vec<(f64, f64)> = (0..3000_u32)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / 3000.0;
            (600.0 + 100.0 * a.cos(), 100.0 * a.sin())
        })
        .collect();
    map.way(10, &many, HOUSE);
    map.house(20, (-100.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(20)]);
    assert_eq!(read.skipped.broken, 10);
}

#[test]
fn a_house_and_its_part_are_one() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 12.0, 10.0, HOUSE);
    map.house(
        2,
        (1.0, 0.0),
        6.0,
        6.0,
        &[("building", "yes"), ("building:part", "yes")],
    );
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(1)]);
    assert_eq!(read.skipped.double, 1);
}

#[test]
fn a_way_and_a_relation_on_each_other_are_one() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 12.0, 10.0, HOUSE);
    let ring = map.osm.ways[&1].nodes.clone();
    map.way_of(2, ring, &[]);
    map.relation(5, 2, None, HOUSE);
    let read = map.read();
    // equal areas: the higher id goes, and a way comes before a relation
    assert_eq!(ids(&read), [BuildingId::Way(1)]);
    assert_eq!(read.skipped.double, 1);
}

#[test]
fn a_way_and_a_relation_with_one_number_differ() {
    let mut map = Map::new(0.5);
    map.house(7, (0.0, 0.0), 12.0, 10.0, HOUSE);
    map.house(8, (200.0, 0.0), 30.0, 30.0, &[]);
    map.house(9, (200.0, 0.0), 10.0, 10.0, &[]);
    map.relation(7, 8, Some(9), HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(7), BuildingId::Relation(7)]);
    // the courtyard is not part of the building
    let court = &read.sites[1];
    assert!((court.area_m2 - 800.0).abs() < 2.0, "{}", court.area_m2);
    assert_ne!(
        BuildingId::Way(7).object(),
        BuildingId::Relation(7).object()
    );
}

#[test]
fn object_ids_go_there_and_back() {
    for id in [
        BuildingId::Way(70),
        BuildingId::Relation(70),
        BuildingId::Way(-3),
    ] {
        let object = id.object();
        assert_eq!(object.preset, BUILDING_PRESET);
        let text = object.to_string();
        assert_eq!(BuildingId::of(&text.parse().unwrap()), Some(id), "{text}");
    }
    assert_eq!(
        BuildingId::Way(70).object().to_string(),
        "building/way/70/0"
    );
    assert_eq!(
        BuildingId::Relation(70).object().to_string(),
        "building/relation/70/0"
    );
    for other in [
        "forest/way/70/0",
        "building/way/70/1",
        "building/node/70/0",
        "building/way/070/0",
        "building/way/+70/0",
        "building/way/x/0",
        "building/way/0",
    ] {
        assert_eq!(BuildingId::of(&other.parse().unwrap()), None, "{other}");
    }
}

#[test]
fn two_neighbours_at_1_to_3_stay_two() {
    let mut map = Map::new(1.0 / 3.0);
    // real neighbours, 1 m apart: at 1:3 their full-size outlines overlap
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (11.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    assert_eq!(read.sites.len(), 2);
    assert_eq!(read.skipped.double, 0);
}

#[test]
fn a_house_across_the_map_edge() {
    let mut map = Map::new(0.5);
    // the map is 4096 m, that is 4096 real metres each way from the middle
    map.house(1, (4093.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (4099.0, 100.0), 10.0, 8.0, HOUSE);
    map.house(3, (0.0, -4099.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(1)]);
    assert_eq!(read.skipped.outside, 2);
}

#[test]
fn the_land_around_and_what_is_inside() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 20.0, 10.0, HOUSE);
    map.house(2, (300.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(10, (0.0, 0.0), 800.0, 800.0, &[("landuse", "residential")]);
    map.house(11, (0.0, 0.0), 100.0, 100.0, &[("landuse", "farmyard")]);
    map.node((3.0, 0.0), &[("shop", "bakery")]);
    map.node((3.0, 40.0), &[("shop", "butcher")]);
    map.node((-3.0, 0.0), &[("natural", "tree")]);
    map.house(12, (-5.0, 0.0), 4.0, 4.0, &[("amenity", "pharmacy")]);
    // the grounds around a building are not inside it, though their middle is
    map.house(13, (0.0, 0.0), 200.0, 200.0, &[("amenity", "school")]);
    let read = map.read();
    let first = &read.sites[0];
    assert_eq!(first.around, Some(Landuse::Farmyard));
    let inside: Vec<&str> = first
        .inside
        .iter()
        .filter_map(|t| t.get("shop").or_else(|| t.get("amenity")))
        .map(String::as_str)
        .collect();
    assert_eq!(inside, ["bakery", "pharmacy"]);
    assert_eq!(read.sites[1].around, Some(Landuse::Residential));
    assert_eq!(read.sites[1].inside, []);
}

#[test]
fn a_building_knows_the_forest_the_camp_the_fields_and_the_works_around_it() {
    for scale in [1.0, 0.5] {
        let mut map = Map::new(scale);
        // in the forest, in its clearing near the edge, and far from it
        map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(2, (120.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(3, (600.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(20, (0.0, 0.0), 200.0, 200.0, &[("landuse", "forest")]);
        // 90 m and 110 m from a field
        map.house(4, (0.0, 890.0), 10.0, 8.0, HOUSE);
        map.house(5, (0.0, -890.0), 10.0, 8.0, HOUSE);
        map.house(21, (0.0, 1030.0), 400.0, 100.0, &[("landuse", "farmland")]);
        map.house(22, (0.0, -1050.0), 400.0, 100.0, &[("landuse", "farmland")]);
        // 50 m from a wood with a field in it: the field reaches it, the wood does not
        map.house(8, (3000.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(
            26,
            (3100.0, 0.0),
            100.0,
            100.0,
            &[("natural", "wood"), ("landuse", "farmland")],
        );
        // on a camp site and in a quarry
        map.house(6, (1500.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(23, (1500.0, 0.0), 90.0, 90.0, &[("tourism", "camp_site")]);
        map.house(7, (-1500.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(24, (-1500.0, 0.0), 90.0, 90.0, &[("landuse", "quarry")]);
        // a building says nothing of the ones in its outline
        map.house(
            25,
            (600.0, 0.0),
            60.0,
            60.0,
            &[("building", "roof"), ("power", "plant")],
        );
        let read = map.read();
        let of = |f: &dyn Fn(&Site) -> bool| {
            (read.sites.iter().filter(|site| f(site)))
                .map(|site| site.id)
                .collect::<Vec<_>>()
        };
        let ways = |ids: &[i64]| {
            ids.iter()
                .map(|&id| BuildingId::Way(id))
                .collect::<Vec<_>>()
        };
        assert_eq!(of(&|s| s.setting.forest), ways(&[1, 2]), "{scale}");
        assert_eq!(of(&|s| s.setting.farmed), ways(&[4, 8]), "{scale}");
        assert_eq!(of(&|s| s.setting.camp), ways(&[6]), "{scale}");
        assert_eq!(
            of(&|s| !s.setting.purposes.is_empty()),
            ways(&[7]),
            "{scale}"
        );
        assert_eq!(read.sites[6].setting.purposes, [Purpose::Quarry]);
    }
}

fn roles_of(map: &Map) -> Vec<Role> {
    let read = map.read();
    let found = groups(&read.sites, map.scale());
    roles(&read.sites, &found, map.scale())
}

#[test]
fn a_church_is_a_landmark() {
    let mut map = Map::new(0.5);
    let tags: &[&[(&str, &str)]] = &[
        &[("building", "church")],
        &[("building", "chapel")],
        &[("building", "yes"), ("amenity", "place_of_worship")],
        &[("building", "school")],
        &[("building", "yes"), ("amenity", "townhall")],
        &[("building", "yes"), ("amenity", "fire_station")],
        &[("building", "train_station")],
        &[("building", "hotel")],
        &[("building", "yes"), ("historic", "yes")],
        &[
            ("building", "yes"),
            ("tourism", "alpine_hut"),
            ("name", "Haus"),
        ],
        &[("building", "yes"), ("tourism", "alpine_hut")],
        &[("building", "yes"), ("historic", "no")],
    ];
    for (i, tags) in tags.iter().enumerate() {
        let i = u32::try_from(i).unwrap();
        map.house(
            i64::from(i) + 1,
            (100.0 * f64::from(i), 0.0),
            10.0,
            8.0,
            tags,
        );
    }
    // a hospital that only a node inside says
    map.house(50, (0.0, 500.0), 10.0, 8.0, HOUSE);
    map.node((0.0, 500.0), &[("amenity", "hospital")]);
    let mut expected = vec![Role::Landmark; 10];
    expected.extend([Role::Main, Role::Main, Role::Landmark]);
    assert_eq!(roles_of(&map), expected);
}

const HOTEL: &[(&str, &str)] = &[("building", "hotel")];

/// `n` houses of 10 by 8 m in a row 20 m apart, so that they are one group of `n`; the last of them has `tags`.
fn row_with(map: &mut Map, n: u32, tags: &[(&str, &str)]) {
    for i in 0..n {
        let of = if i + 1 == n { tags } else { HOUSE };
        map.house(i64::from(i) + 1, (20.0 * f64::from(i), 0.0), 10.0, 8.0, of);
    }
}

#[test]
fn a_hotel_in_a_village_is_a_main_building() {
    let mut map = Map::new(0.5);
    // nine buildings are a village, and the last of them a hotel
    row_with(&mut map, 9, HOTEL);
    // only points of interest stay: a hotel is one more house of a village
    assert_eq!(roles_of(&map), vec![Role::Main; 9]);
}

#[test]
fn a_hotel_alone_and_on_a_farm_is_a_landmark() {
    let mut map = Map::new(0.5);
    // alone
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOTEL);
    // and on a farm of three buildings
    map.house(2, (200.0, 0.0), 10.0, 8.0, HOTEL);
    map.house(3, (220.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(4, (240.0, 0.0), 10.0, 8.0, HOUSE);
    assert_eq!(
        roles_of(&map),
        [Role::Landmark, Role::Landmark, Role::Main, Role::Main]
    );
}

#[test]
fn a_historic_hotel_in_a_town_is_a_landmark() {
    let mut map = Map::new(0.5);
    // a town of 61 buildings, the last one a hotel that is a landmark for its age too
    row_with(&mut map, 61, &[("building", "hotel"), ("historic", "yes")]);
    let roles = roles_of(&map);
    assert_eq!(roles.get(60), Some(&Role::Landmark));
    assert!(roles.iter().take(60).all(|&role| role == Role::Main));
}

#[test]
fn a_hotel_with_a_supermarket_inside_is_a_landmark_in_a_town() {
    let mut map = Map::new(0.5);
    row_with(&mut map, 61, HOTEL);
    map.node((1200.0, 0.0), &[("shop", "supermarket")]);
    let roles = roles_of(&map);
    assert_eq!(roles.get(60), Some(&Role::Landmark));
    assert!(roles.iter().take(60).all(|&role| role == Role::Main));
}

#[test]
fn the_kind_of_a_group_does_not_depend_on_a_hotel() {
    let mut map = Map::new(0.5);
    row_with(&mut map, 8, HOUSE);
    let eight = groups(&map.read().sites, map.scale());
    assert_eq!(eight.len(), 1);
    assert_eq!(eight[0].kind, GroupKind::Farm);
    // a hotel counts for the size of its group as any other building does
    map.house(9, (160.0, 0.0), 10.0, 8.0, HOTEL);
    let nine = groups(&map.read().sites, map.scale());
    assert_eq!(nine.len(), 1);
    assert_eq!(nine[0].kind, GroupKind::Village);
}

#[test]
fn a_garage_and_a_small_house_beside_a_larger_one_are_outbuildings() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 12.0, 10.0, HOUSE);
    map.house(2, (18.0, 0.0), 5.0, 6.0, HOUSE);
    map.house(3, (-200.0, 0.0), 8.0, 8.0, &[("building", "garage")]);
    map.house(4, (-240.0, 0.0), 8.0, 8.0, &[("building", "shed")]);
    map.house(
        5,
        (-280.0, 0.0),
        8.0,
        8.0,
        &[("building", "farm_auxiliary")],
    );
    // in the same group as house 1 but further than 25 m from it, wall to wall
    map.house(6, (-45.0, 0.0), 5.0, 5.0, HOUSE);
    assert_eq!(
        roles_of(&map),
        [
            Role::Main,
            Role::Outbuilding,
            Role::Outbuilding,
            Role::Outbuilding,
            Role::Outbuilding,
            Role::Main,
        ]
    );
}

#[test]
fn a_lone_hut_of_30_m2_is_a_main_building() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 6.0, 5.0, &[("building", "hut")]);
    // one as large beside it is not larger
    map.house(2, (10.0, 0.0), 6.0, 5.0, &[("building", "hut")]);
    assert_eq!(roles_of(&map), [Role::Main, Role::Main]);
}

#[test]
fn the_order_of_the_input_does_not_count() {
    // `turn` is the corner a ring starts at and `back` its direction; both also order the members of a relation
    let build = |order: &[i64], turn: usize, back: bool| {
        let mut map = Map::new(0.5);
        let corners = |at, width| {
            let mut c = rect(at, width, 8.0);
            c.rotate_left(turn);
            if back {
                c.reverse();
            }
            c
        };
        for &i in order {
            let east = 30.0 * f64::from(u32::try_from(i).unwrap());
            let width = 10.0 + f64::from(u32::try_from(i % 3).unwrap());
            map.way(i, &corners((east, 0.0), width), HOUSE);
        }
        // the same place twice: the lower id stays, however it came
        map.way(90, &corners((500.0, 0.0), 10.0), HOUSE);
        map.way(91, &corners((500.0, 0.0), 10.0), HOUSE);
        // a ring of two ways
        let c = corners((600.0, 0.0), 10.0);
        let ids: Vec<i64> = c.iter().map(|&p| map.node(p, &[])).collect();
        map.way_of(92, vec![ids[0], ids[1], ids[2]], &[]);
        map.way_of(93, vec![ids[2], ids[3], ids[0]], &[]);
        let mut members = [(92, "outer"), (93, "outer")];
        if back {
            members.reverse();
        }
        map.members(1, &members, HOUSE);
        let read = map.read();
        let found = groups(&read.sites, map.scale());
        let areas: Vec<i64> = read
            .sites
            .iter()
            .map(|s| format!("{:.0}", s.area_m2 * 10.0).parse().unwrap())
            .collect();
        (
            ids_and_tags(&read),
            areas,
            found
                .iter()
                .map(|g| (g.kind, g.members.clone()))
                .collect::<Vec<_>>(),
            roles(&read.sites, &found, map.scale()),
        )
    };
    let up = build(&[1, 2, 3, 4, 5, 6], 0, false);
    let kept: Vec<BuildingId> = up.0.iter().map(|s| s.0).collect();
    assert!(kept.contains(&BuildingId::Way(90)) && !kept.contains(&BuildingId::Way(91)));
    assert!(kept.contains(&BuildingId::Relation(1)));
    for (turn, back) in [(1, false), (2, true), (3, true)] {
        assert_eq!(up, build(&[6, 3, 1, 5, 2, 4], turn, back), "{turn} {back}");
    }
}

fn ids_and_tags(read: &ReadSites) -> Vec<(BuildingId, BTreeMap<String, String>)> {
    read.sites.iter().map(|s| (s.id, s.tags.clone())).collect()
}

/// An L with arms 8 m wide, 30 by 30 m, its corner at (0, 0).
const ELL: [(f64, f64); 6] = [
    (0.0, 0.0),
    (30.0, 0.0),
    (30.0, 8.0),
    (8.0, 8.0),
    (8.0, 30.0),
    (0.0, 30.0),
];

/// A U, 30 by 24 m, open to the north between its arms.
const YOU: [(f64, f64); 8] = [
    (0.0, 0.0),
    (30.0, 0.0),
    (30.0, 24.0),
    (22.0, 24.0),
    (22.0, 8.0),
    (8.0, 8.0),
    (8.0, 24.0),
    (0.0, 24.0),
];

#[test]
fn a_house_in_the_nook_of_an_l_stays() {
    let mut map = Map::new(0.5);
    map.way(1, &ELL, HOUSE);
    // in the middle of the box of the L, so that the rectangles overlap, but clear of its walls
    map.house(2, (14.0, 14.0), 10.0, 10.0, HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(1), BuildingId::Way(2)]);
}

#[test]
fn a_house_in_a_u_stays() {
    let mut map = Map::new(0.5);
    map.way(1, &YOU, HOUSE);
    map.house(2, (15.0, 15.0), 10.0, 10.0, HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(1), BuildingId::Way(2)]);
}

#[test]
fn a_house_in_a_courtyard_stays() {
    let mut map = Map::new(0.5);
    map.house(10, (0.0, 0.0), 40.0, 40.0, &[]);
    map.house(11, (0.0, 0.0), 24.0, 24.0, &[]);
    map.relation(1, 10, Some(11), HOUSE);
    map.house(2, (0.0, 0.0), 12.0, 12.0, HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(2), BuildingId::Relation(1)]);
}

#[test]
fn the_same_house_twice_is_one_whatever_its_shape() {
    // the middle of a U is not in the U
    let mut map = Map::new(0.5);
    map.way(1, &YOU, HOUSE);
    let ring = map.osm.ways[&1].nodes.clone();
    map.way_of(2, ring, HOUSE);
    // nor is that of a house round a courtyard in the house
    map.house(10, (200.0, 0.0), 30.0, 30.0, &[]);
    map.house(11, (200.0, 0.0), 14.0, 14.0, &[]);
    map.relation(1, 10, Some(11), HOUSE);
    map.relation(2, 10, Some(11), HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(1), BuildingId::Relation(1)]);
    assert_eq!(read.skipped.double, 2);
}

#[test]
fn a_double_hands_over_what_it_says() {
    let mut map = Map::new(0.5);
    map.house(
        1,
        (0.0, 0.0),
        12.0,
        10.0,
        &[("building", "yes"), ("name", "Old")],
    );
    map.house(
        2,
        (0.0, 0.0),
        12.0,
        10.0,
        &[
            ("building", "church"),
            ("historic", "yes"),
            ("name", "New"),
            ("roof:shape", "flat"),
        ],
    );
    map.house(3, (100.0, 0.0), 12.0, 10.0, &[("building", "house")]);
    map.house(4, (100.0, 0.0), 8.0, 8.0, &[("building", "church")]);
    let read = map.read();
    let tags = &read.sites[0].tags;
    assert_eq!(tags.get("building").unwrap(), "church");
    assert_eq!(tags.get("historic").unwrap(), "yes");
    assert_eq!(tags.get("name").unwrap(), "Old");
    assert_eq!(tags.get("roof:shape"), None);
    // what the one that stays says itself is not changed
    assert_eq!(read.sites[1].tags.get("building").unwrap(), "house");
}

#[test]
fn of_several_outer_rings_the_largest_is_the_building() {
    let mut map = Map::new(0.5);
    map.house(10, (0.0, 0.0), 6.0, 5.0, &[]);
    map.house(11, (100.0, 0.0), 20.0, 10.0, &[]);
    map.house(12, (200.0, 0.0), 8.0, 8.0, &[]);
    map.members(1, &[(10, "outer"), (11, "outer"), (12, "")], HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Relation(1)]);
    assert!((read.sites[0].area_m2 - 200.0).abs() < 1.0);
}

#[test]
fn an_outer_ring_of_several_ways_is_joined() {
    let mut map = Map::new(0.5);
    let ids_of: Vec<i64> = rect((0.0, 0.0), 12.0, 10.0)
        .into_iter()
        .map(|p| map.node(p, &[]))
        .collect();
    map.way_of(10, vec![ids_of[0], ids_of[1]], &[]);
    // the other way round
    map.way_of(11, vec![ids_of[3], ids_of[2], ids_of[1]], &[]);
    map.way_of(12, vec![ids_of[3], ids_of[0]], &[]);
    map.members(1, &[(10, "outer"), (11, "outer"), (12, "outer")], HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Relation(1)]);
    assert!((read.sites[0].area_m2 - 120.0).abs() < 1.0);
}

#[test]
fn a_relation_with_an_open_or_missing_outer_way_is_broken() {
    let mut map = Map::new(0.5);
    let open: Vec<i64> = rect((0.0, 0.0), 12.0, 10.0)
        .into_iter()
        .map(|p| map.node(p, &[]))
        .collect();
    map.way_of(10, open, &[]);
    map.members(1, &[(10, "outer")], HOUSE);
    // one outer ring is there, another way of the outline is not
    map.house(11, (100.0, 0.0), 12.0, 10.0, &[]);
    map.members(2, &[(11, "outer"), (999, "outer")], HOUSE);
    // a hole that is not there does no harm
    map.house(12, (200.0, 0.0), 12.0, 10.0, &[]);
    map.members(3, &[(12, "outer"), (999, "inner")], HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Relation(3)]);
    assert_eq!(read.skipped.broken, 2);
}

#[test]
fn a_land_use_ring_that_touches_itself_still_counts() {
    let mut map = Map::new(0.5);
    // pinched at (100, 0)
    map.way(
        10,
        &[
            (-100.0, -100.0),
            (100.0, -100.0),
            (100.0, 0.0),
            (120.0, -10.0),
            (120.0, 10.0),
            (100.0, 0.0),
            (100.0, 100.0),
            (-100.0, 100.0),
        ],
        &[("landuse", "farmyard")],
    );
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    assert_eq!(read.sites[0].around, Some(Landuse::Farmyard));
}

#[test]
fn a_prayer_room_inside_makes_no_landmark() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 20.0, 10.0, HOUSE);
    map.node((0.0, 0.0), &[("amenity", "place_of_worship")]);
    map.house(2, (200.0, 0.0), 20.0, 10.0, HOUSE);
    map.node((200.0, 0.0), &[("tourism", "hotel")]);
    map.house(3, (400.0, 0.0), 20.0, 10.0, HOUSE);
    map.node((400.0, 0.0), &[("tourism", "alpine_hut"), ("name", "Haus")]);
    assert_eq!(roles_of(&map), [Role::Main, Role::Landmark, Role::Landmark]);
}

#[test]
fn many_buildings_on_one_spot_are_read_fast() {
    let mut map = Map::new(0.5);
    let nodes = map.ring(&rect((0.0, 0.0), 10.0, 8.0));
    for id in 1..=20_000 {
        map.way_of(id, nodes.clone(), HOUSE);
    }
    let read = map.read();
    assert_eq!(read.sites.len(), 1);
    assert_eq!(read.skipped.double, 19_999);
}

#[test]
fn a_small_double_does_not_make_the_large_house_what_it_is() {
    let mut map = Map::new(0.5);
    // 20 m2 of garage in 200 m2 of house
    map.house(1, (0.0, 0.0), 20.0, 10.0, HOUSE);
    map.house(2, (0.0, 0.0), 5.0, 4.0, &[("building", "garage")]);
    // a chapel of 30 m2 in a nursing home of 3000 m2
    map.house(3, (200.0, 0.0), 60.0, 50.0, &[("building", "yes")]);
    map.house(4, (200.0, 0.0), 6.0, 5.0, &[("building", "chapel")]);
    // a garage of 48 m2 round a house of 20 m2 with a place of worship
    map.house(5, (400.0, 0.0), 8.0, 6.0, &[("building", "garage")]);
    map.house(
        6,
        (400.0, 0.0),
        5.0,
        4.0,
        &[("building", "yes"), ("amenity", "place_of_worship")],
    );
    let read = map.read();
    assert_eq!(
        ids(&read),
        [BuildingId::Way(1), BuildingId::Way(3), BuildingId::Way(5)]
    );
    assert_eq!(read.skipped.double, 3);
    assert_eq!(read.sites[0].tags.get("building").unwrap(), "yes");
    assert_eq!(read.sites[1].tags.get("building").unwrap(), "yes");
    assert_eq!(roles_of(&map), [Role::Main, Role::Main, Role::Outbuilding]);
}

#[test]
fn tags_are_handed_over_from_60_percent_of_the_area() {
    let mut map = Map::new(0.5);
    for (id, east, width) in [(1, 0.0, 6.1), (3, 200.0, 5.9)] {
        map.house(id, (east, 0.0), 10.0, 10.0, HOUSE);
        map.house(id + 1, (east, 0.0), width, 10.0, &[("building", "church")]);
    }
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(1), BuildingId::Way(3)]);
    assert_eq!(read.sites[0].tags.get("building").unwrap(), "church");
    assert_eq!(read.sites[1].tags.get("building").unwrap(), "yes");
}

#[test]
fn an_outbuilding_takes_no_use_from_its_double() {
    for kind in ["garage", "garages", "shed", "farm_auxiliary"] {
        let mut map = Map::new(0.5);
        map.house(1, (0.0, 0.0), 8.0, 6.0, &[("building", kind)]);
        map.house(
            2,
            (0.0, 0.0),
            8.0,
            5.0,
            &[
                ("building", "yes"),
                ("amenity", "place_of_worship"),
                ("historic", "yes"),
                ("railway", "station"),
                ("tourism", "information"),
                ("name", "Kept"),
            ],
        );
        let read = map.read();
        let tags = &read.sites[0].tags;
        for key in ["amenity", "historic", "railway", "tourism"] {
            assert_eq!(tags.get(key), None, "{kind} {key}");
        }
        assert_eq!(tags.get("name").unwrap(), "Kept");
        assert_eq!(roles_of(&map), [Role::Outbuilding], "{kind}");
    }
}

#[test]
fn a_crossed_land_use_ring_does_not_pass_for_a_small_one() {
    let mut map = Map::new(0.5);
    // a figure eight, 400 m across, whose halves all but cancel
    map.way(
        10,
        &[
            (-200.0, -200.0),
            (200.0, 200.0),
            (200.0, -200.0),
            (-200.0, 190.0),
        ],
        &[("landuse", "farmyard")],
    );
    map.house(
        11,
        (150.0, 0.0),
        100.0,
        100.0,
        &[("landuse", "residential")],
    );
    map.house(1, (150.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    assert_eq!(read.sites[0].around, Some(Landuse::Residential));
}

#[test]
fn a_site_knows_which_farmyard_it_lies_in() {
    let mut map = Map::new(0.5);
    // the farmyards are numbered in the order they are read, whatever their size
    map.way(
        10,
        &rect((0.0, 0.0), 200.0, 200.0),
        &[("landuse", "farmyard")],
    );
    map.way(
        11,
        &rect((0.0, 0.0), 60.0, 60.0),
        &[("landuse", "farmyard")],
    );
    map.way(
        12,
        &rect((600.0, 0.0), 100.0, 100.0),
        &[("landuse", "farmyard")],
    );
    // a house in both farmyards lies in the smaller one, as `around` decides; one beside them in none
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (60.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(3, (600.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(4, (-900.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let yards: Vec<Option<usize>> = read.sites.iter().map(|site| site.farmyard).collect();
    assert_eq!(yards, [Some(1), Some(0), Some(2), None]);
    // and the kind of the land use is what it was
    assert_eq!(read.sites[0].around, Some(Landuse::Farmyard));
    assert_eq!(read.sites[3].around, None);
}

#[test]
fn a_part_of_a_building_is_its_own_object() {
    let way = BuildingId::Way(77);
    assert_eq!(way.part(0), way.object());
    assert_eq!(way.part(3).feature, "way/77");
    assert_eq!(way.part(3).slot, 3);
    assert_eq!(way.part(3).preset, BUILDING_PRESET);
    // only the whole building is a building: an edit of one part is told, not taken for the whole
    assert_eq!(BuildingId::of(&way.part(1)), None);
    let relation = BuildingId::Relation(5);
    assert_eq!(relation.part(1).feature, "relation/5");
    assert_eq!(BuildingId::of(&relation.part(0)), Some(relation));
}

#[test]
fn a_supermarket_a_mall_a_police_station_a_pharmacy_and_a_museum_are_landmarks() {
    // the maintainer (2026-12-28): "churches, medieval castles, supermarkets and similar things" should stay if
    // possible, so a shop, a police station, a clinic, a pharmacy, a petrol station, a library, a theatre, a cinema and
    // a museum count as a landmark, on the building's tags or on what is inside it. Other shops, restaurants, banks,
    // offices and doctors do not.
    let mut map = Map::new(0.5);
    let own: &[&[(&str, &str)]] = &[
        &[("building", "supermarket")],
        &[("building", "police")],
        &[("building", "yes"), ("shop", "supermarket")],
        &[("building", "yes"), ("shop", "department_store")],
        &[("building", "yes"), ("shop", "mall")],
        &[("building", "yes"), ("amenity", "police")],
        &[("building", "yes"), ("amenity", "clinic")],
        &[("building", "yes"), ("amenity", "pharmacy")],
        &[("building", "yes"), ("amenity", "fuel")],
        &[("building", "yes"), ("amenity", "library")],
        &[("building", "yes"), ("amenity", "theatre")],
        &[("building", "yes"), ("amenity", "cinema")],
        &[("building", "yes"), ("tourism", "museum")],
    ];
    let inside: &[&[(&str, &str)]] = &[
        &[("shop", "supermarket")],
        &[("shop", "department_store")],
        &[("shop", "mall")],
        &[("amenity", "police")],
        &[("amenity", "clinic")],
        &[("amenity", "pharmacy")],
        &[("amenity", "fuel")],
        &[("amenity", "library")],
        &[("amenity", "theatre")],
        &[("amenity", "cinema")],
        &[("tourism", "museum")],
    ];
    let none: &[&[(&str, &str)]] = &[
        &[("building", "yes"), ("shop", "bakery")],
        &[("building", "yes"), ("shop", "clothes")],
        &[("building", "yes"), ("amenity", "restaurant")],
        &[("building", "yes"), ("amenity", "bank")],
        &[("building", "yes"), ("amenity", "doctors")],
    ];
    let mut expected: Vec<Role> = Vec::new();
    for (i, tags) in own.iter().enumerate() {
        let i = u32::try_from(i).unwrap();
        map.house(
            i64::from(i) + 1,
            (200.0 * f64::from(i), 0.0),
            10.0,
            8.0,
            tags,
        );
        expected.push(Role::Landmark);
    }
    // the same tags as what is inside, which is as good for a building that is none
    for (i, tags) in inside.iter().enumerate() {
        let i = u32::try_from(i).unwrap();
        let at = (200.0 * f64::from(i), 300.0);
        map.house(i64::from(i) + 100, at, 10.0, 8.0, HOUSE);
        map.node(at, tags);
        expected.push(Role::Landmark);
    }
    for (i, tags) in none.iter().enumerate() {
        let i = u32::try_from(i).unwrap();
        map.house(
            i64::from(i) + 200,
            (200.0 * f64::from(i), 600.0),
            10.0,
            8.0,
            tags,
        );
        expected.push(Role::Main);
    }
    // a bakery inside makes no landmark of the house either
    map.house(300, (0.0, 900.0), 10.0, 8.0, HOUSE);
    map.node((0.0, 900.0), &[("shop", "bakery")]);
    expected.push(Role::Main);
    // and a pharmacy inside a garage is none: what an outbuilding holds does not count
    map.house(301, (0.0, 1200.0), 8.0, 6.0, &[("building", "garage")]);
    map.node((0.0, 1200.0), &[("amenity", "pharmacy")]);
    expected.push(Role::Outbuilding);
    assert_eq!(roles_of(&map), expected);
}

#[test]
fn what_an_outbuilding_holds_makes_no_landmark_of_it() {
    let mut map = Map::new(0.5);
    let kinds = ["shed", "garage", "garages", "farm_auxiliary"];
    for (i, kind) in kinds.iter().enumerate() {
        let i = u32::try_from(i).unwrap();
        let at = (200.0 * f64::from(i), 0.0);
        map.house(i64::from(i) + 1, at, 8.0, 6.0, &[("building", kind)]);
        map.node(at, &[("amenity", "school")]);
        map.node(at, &[("tourism", "hotel")]);
        map.node(at, &[("tourism", "alpine_hut"), ("name", "Haus")]);
    }
    // its own tags still count
    map.house(
        9,
        (2000.0, 0.0),
        8.0,
        6.0,
        &[("building", "garage"), ("amenity", "fire_station")],
    );
    let mut expected = vec![Role::Outbuilding; kinds.len()];
    expected.push(Role::Landmark);
    assert_eq!(roles_of(&map), expected);
}

fn plain(width: f64, depth: f64) -> Site {
    site(1, (0.0, 0.0), width, depth, HOUSE)
}

fn main_in(group: GroupKind) -> Standing {
    Standing {
        group,
        role: Role::Main,
    }
}

fn village() -> Standing {
    main_in(GroupKind::Village)
}

fn path_of(model: Option<&BuildingModel>) -> Option<&str> {
    model.map(|m| m.path.as_str())
}

fn chosen<'a>(site: &Site, at: Standing, set: &ModelSet<'a>) -> Option<&'a str> {
    path_of(provisional(
        site,
        Category::House,
        at,
        &Suits::default(),
        set,
        0,
    ))
}

fn in_village(site: &Site) -> Category {
    category(site, GroupKind::Village, Role::Main, false, false)
}

#[test]
#[expect(clippy::too_many_lines, reason = "one row for each tag of the table")]
fn each_tag_of_the_table() {
    use Category as C;
    let table: &[(&str, &str, C)] = &[
        ("building", "church", C::Church),
        ("building", "cathedral", C::Church),
        ("building", "monastery", C::Church),
        ("building", "chapel", C::Chapel),
        ("building", "school", C::School),
        ("building", "kindergarten", C::School),
        ("building", "college", C::School),
        ("building", "university", C::School),
        ("building", "hospital", C::Hospital),
        ("building", "clinic", C::Hospital),
        ("building", "fire_station", C::FireStation),
        ("building", "police", C::Police),
        ("building", "townhall", C::Office),
        ("building", "public", C::Office),
        ("building", "civic", C::Office),
        ("building", "government", C::Office),
        ("building", "office", C::Office),
        ("building", "commercial", C::Office),
        ("building", "retail", C::Shop),
        ("building", "shop", C::Shop),
        ("building", "supermarket", C::Shop),
        ("building", "kiosk", C::Shop),
        ("building", "hotel", C::Hotel),
        ("building", "train_station", C::Station),
        ("building", "station", C::Station),
        ("building", "industrial", C::Industrial),
        ("building", "manufacture", C::Industrial),
        ("building", "warehouse", C::Warehouse),
        ("building", "hangar", C::Warehouse),
        ("building", "workshop", C::Workshop),
        ("building", "garage", C::Garage),
        ("building", "garages", C::Garage),
        ("building", "shed", C::Shed),
        ("building", "hut", C::Hut),
        ("building", "cabin", C::Hut),
        ("building", "greenhouse", C::Greenhouse),
        ("building", "glasshouse", C::Greenhouse),
        // 80 m2, by the farm sizes
        ("building", "farm_auxiliary", C::Workshop),
        ("building", "cowshed", C::Workshop),
        ("building", "barn", C::Barn),
        ("building", "stable", C::Stable),
        ("building", "sty", C::Stable),
        ("building", "house", C::House),
        ("building", "detached", C::House),
        ("building", "semidetached_house", C::House),
        ("building", "bungalow", C::House),
        ("building", "villa", C::House),
        ("building", "farm", C::House),
        ("building", "farmhouse", C::House),
        ("building", "residential", C::House),
        ("building", "terrace", C::RowHouse),
        ("building", "apartments", C::Apartment),
        ("building", "dormitory", C::Apartment),
        ("amenity", "monastery", C::Church),
        ("amenity", "school", C::School),
        ("amenity", "kindergarten", C::School),
        ("amenity", "college", C::School),
        ("amenity", "university", C::School),
        ("amenity", "hospital", C::Hospital),
        ("amenity", "clinic", C::Hospital),
        ("amenity", "fire_station", C::FireStation),
        ("amenity", "police", C::Police),
        ("amenity", "townhall", C::Office),
        ("amenity", "courthouse", C::Office),
        ("amenity", "community_centre", C::Office),
        ("amenity", "bank", C::Office),
        ("amenity", "post_office", C::Office),
        ("amenity", "dentist", C::Office),
        ("amenity", "bar", C::Shop),
        ("amenity", "fast_food", C::Shop),
        ("amenity", "biergarten", C::Shop),
        ("amenity", "ice_cream", C::Shop),
        ("amenity", "marketplace", C::Shop),
        ("amenity", "doctors", C::Office),
        ("amenity", "restaurant", C::Shop),
        ("amenity", "pub", C::Shop),
        ("amenity", "cafe", C::Shop),
        ("amenity", "pharmacy", C::Shop),
        ("amenity", "fuel", C::Shop),
        ("shop", "bakery", C::Shop),
        ("office", "lawyer", C::Office),
        ("craft", "carpenter", C::Workshop),
        ("tourism", "hotel", C::Hotel),
        ("tourism", "hostel", C::Hotel),
        ("tourism", "motel", C::Hotel),
        ("tourism", "chalet", C::House),
        ("tourism", "guest_house", C::House),
        ("tourism", "alpine_hut", C::Hut),
        ("tourism", "wilderness_hut", C::Hut),
        ("historic", "church", C::Church),
        ("historic", "monastery", C::Church),
        ("historic", "chapel", C::Chapel),
        ("historic", "wayside_chapel", C::Chapel),
        ("historic", "wayside_shrine", C::Chapel),
        ("railway", "station", C::Station),
        ("railway", "halt", C::Station),
        ("man_made", "works", C::Industrial),
    ];
    for &(key, value, expected) in table {
        let mut tags = vec![(key, value)];
        if key != "building" {
            tags.insert(0, ("building", "yes"));
        }
        let house = site(1, (0.0, 0.0), 10.0, 8.0, &tags);
        assert_eq!(in_village(&house), expected, "{key}={value}");
    }
    // a place of worship is a chapel while it is small
    for (side, expected) in [(8.0, Category::Chapel), (12.0, Category::Church)] {
        let tags = [("building", "yes"), ("amenity", "place_of_worship")];
        let house = site(1, (0.0, 0.0), side, 8.0, &tags);
        assert_eq!(in_village(&house), expected, "{side}");
    }
    // whatever else is written falls through to the next rule
    for (key, value) in [
        ("building", "no such thing"),
        ("building", ""),
        ("amenity", "bench"),
        ("shop", "vacant"),
        ("shop", "no"),
        ("office", "no"),
        ("tourism", "museum"),
        ("historic", "yes"),
        ("man_made", "mast"),
    ] {
        let tags = if key == "building" {
            vec![(key, value)]
        } else {
            vec![("building", "yes"), (key, value)]
        };
        let house = site(1, (0.0, 0.0), 10.0, 8.0, &tags);
        assert_eq!(in_village(&house), Category::House, "{key}={value}");
    }
}

#[test]
fn the_own_tags_count_before_what_is_inside_and_around() {
    let mut house = plain(10.0, 8.0);
    house.around = Some(Landuse::Industrial);
    assert_eq!(in_village(&house), Category::Workshop);
    house.inside = vec![tags_of(&[("shop", "bakery")])];
    assert_eq!(in_village(&house), Category::Shop);
    house.tags = tags_of(&[("building", "house")]);
    assert_eq!(in_village(&house), Category::House);
    // a prayer room makes no church, and the school counts before the café in it
    let mut house = plain(30.0, 20.0);
    house.inside = vec![tags_of(&[("amenity", "place_of_worship")])];
    assert_eq!(in_village(&house), Category::Apartment);
    house.inside = vec![
        tags_of(&[("amenity", "cafe")]),
        tags_of(&[("amenity", "school")]),
    ];
    assert_eq!(in_village(&house), Category::School);
}

#[test]
fn a_shop_inside_makes_a_shop() {
    let mut house = plain(10.0, 8.0);
    house.inside = vec![
        tags_of(&[("amenity", "bench")]),
        tags_of(&[("shop", "butcher")]),
    ];
    assert_eq!(in_village(&house), Category::Shop);
}

#[test]
fn yes_in_a_village_is_a_house_and_above_250_m2_an_apartment_house() {
    for group in [GroupKind::Village, GroupKind::Town] {
        let of = |width| category(&plain(width, 10.0), group, Role::Main, false, false);
        assert_eq!(of(25.0), Category::House);
        assert_eq!(of(25.1), Category::Apartment);
    }
    // alone in the country the tiny one is a hut; the large one is a barn only by the fields (`buildings_fit.rs`)
    let of = |width| {
        category(
            &plain(width, 5.0),
            GroupKind::Single,
            Role::Main,
            false,
            false,
        )
    };
    assert_eq!(of(7.0), Category::Hut);
    assert_eq!(of(10.0), Category::House);
    assert_eq!(of(51.0), Category::Apartment);
    // an outbuilding is a shed
    let shed = category(
        &plain(6.0, 5.0),
        GroupKind::Village,
        Role::Outbuilding,
        false,
        false,
    );
    assert_eq!(shed, Category::Shed);
}

#[test]
fn the_area_around_counts_before_the_size() {
    for (around, width, expected) in [
        (Landuse::Industrial, 5.0, Category::Shed),
        (Landuse::Industrial, 20.0, Category::Workshop),
        (Landuse::Industrial, 30.0, Category::Industrial),
        (Landuse::Commercial, 20.0, Category::Office),
        (Landuse::Retail, 20.0, Category::Shop),
        (Landuse::Retail, 3.0, Category::Shed),
        (Landuse::Residential, 20.0, Category::House),
        (Landuse::Farmyard, 20.0, Category::Barn),
    ] {
        let mut house = plain(width, 10.0);
        house.around = Some(around);
        assert_eq!(in_village(&house), expected, "{around:?} {width}");
    }
}

#[test]
fn the_first_building_of_a_farm_is_the_house() {
    let of = |tags: &[(&str, &str)], width: f64, first: bool| {
        let house = site(1, (0.0, 0.0), width, 10.0, tags);
        category(&house, GroupKind::Farm, Role::Main, first, false)
    };
    assert_eq!(of(HOUSE, 30.0, true), Category::House);
    assert_eq!(of(HOUSE, 5.9, false), Category::Shed);
    assert_eq!(of(HOUSE, 6.0, false), Category::Workshop);
    assert_eq!(of(HOUSE, 12.0, false), Category::Barn);
    assert_eq!(of(HOUSE, 40.0, false), Category::Barn);
    for kind in ["farm_auxiliary", "cowshed"] {
        let tags = [("building", kind)];
        assert_eq!(of(&tags, 15.0, false), Category::Stable, "{kind}");
        assert_eq!(of(&tags, 14.9, false), Category::Barn, "{kind}");
        assert_eq!(of(&tags, 5.0, false), Category::Shed, "{kind}");
    }
    assert_eq!(of(&[("building", "barn")], 5.0, true), Category::Barn);
}

#[test]
fn touching_town_houses_are_row_houses() {
    let of = |tags: &[(&str, &str)], group, role, touches| {
        let house = site(1, (0.0, 0.0), 30.0, 10.0, tags);
        category(&house, group, role, false, touches)
    };
    for tags in [
        HOUSE,
        &[("building", "house")],
        &[("building", "residential")],
    ] {
        assert_eq!(
            of(tags, GroupKind::Town, Role::Main, true),
            Category::RowHouse,
            "{tags:?}"
        );
    }
    assert_eq!(
        of(HOUSE, GroupKind::Village, Role::Main, true),
        Category::Apartment
    );
    assert_eq!(
        of(HOUSE, GroupKind::Town, Role::Landmark, true),
        Category::Apartment
    );
    let detached = [("building", "detached")];
    assert_eq!(
        of(&detached, GroupKind::Town, Role::Main, true),
        Category::House
    );
}

#[test]
fn houses_touch_when_less_than_half_a_metre_is_between_them() {
    let mut map = Map::new(0.5);
    // more than 60 buildings far apart make no town, so the town is one row and its neighbours
    for i in 0..70_u32 {
        map.house(
            i64::from(i) + 100,
            (f64::from(i) * 30.0, 200.0),
            8.0,
            8.0,
            HOUSE,
        );
    }
    map.house(1, (0.0, 160.0), 8.0, 8.0, HOUSE);
    map.house(2, (8.4, 160.0), 8.0, 8.0, HOUSE);
    map.house(3, (17.0, 160.0), 8.0, 8.0, HOUSE);
    let read = map.read();
    let found = groups(&read.sites, map.scale());
    let roles = roles(&read.sites, &found, map.scale());
    let touches = touching(&read.sites, &found, &roles, map.scale());
    let of: Vec<BuildingId> = read
        .sites
        .iter()
        .zip(&touches)
        .filter_map(|(site, &touches)| touches.then_some(site.id))
        .collect();
    assert_eq!(of, [BuildingId::Way(1), BuildingId::Way(2)]);
}

#[test]
fn a_long_house_gets_a_long_model() {
    let models = [
        model("square", Category::House, 10.0, 10.0),
        // long side first or second: the longer side goes with the longer
        model("long", Category::House, 6.0, 16.0),
    ];
    let set = ModelSet::new(&models);
    assert_eq!(chosen(&plain(16.0, 6.0), village(), &set), Some("long"));
    assert_eq!(chosen(&plain(10.0, 9.0), village(), &set), Some("square"));
}

#[test]
fn what_fits_counts_before_a_better_score() {
    let mut models = [
        model("fits", Category::House, 12.4, 8.0),
        model("large", Category::House, 12.6, 8.0),
    ];
    models[1].weight = 10.0;
    let set = ModelSet::new(&models);
    assert_eq!(chosen(&plain(10.0, 8.0), village(), &set), Some("fits"));
    // a landmark takes the best whatever its size
    let landmark = Standing {
        group: GroupKind::Village,
        role: Role::Landmark,
    };
    assert_eq!(chosen(&plain(10.0, 8.0), landmark, &set), Some("large"));
}

#[test]
fn nothing_fits_takes_the_nearest_size() {
    let mut models = [
        model("near", Category::House, 14.0, 9.0),
        model("far", Category::House, 30.0, 20.0),
    ];
    models[1].weight = 10.0;
    let set = ModelSet::new(&models);
    assert_eq!(chosen(&plain(6.0, 5.0), village(), &set), Some("near"));
}

#[test]
fn storeys_entrances_loot_and_weight_count() {
    let base = model("a", Category::House, 10.0, 8.0);
    let better = |change: &dyn Fn(&mut BuildingModel), tags: &[(&str, &str)]| {
        let mut other = model("b", Category::House, 10.0, 8.0);
        change(&mut other);
        let house = site(1, (0.0, 0.0), 10.0, 8.0, tags);
        let models = [base.clone(), other];
        let set = ModelSet::new(&models);
        for seed in 0..8 {
            let found = provisional(
                &house,
                Category::House,
                village(),
                &Suits::default(),
                &set,
                seed,
            );
            assert_eq!(path_of(found), Some("b"), "{tags:?} {seed}");
        }
    };
    better(&|m| m.shape.enterable = true, HOUSE);
    better(&|m| m.loot = true, HOUSE);
    better(&|m| m.weight = 1.1, HOUSE);
    let levels = [("building", "yes"), ("building:levels", "2")];
    better(&|m| m.storeys = 2, &levels);
    better(
        &|m| m.storeys = 3,
        &[("building", "yes"), ("building:levels", "4")],
    );
}

fn landmark_in(group: GroupKind) -> Standing {
    Standing {
        group,
        role: Role::Landmark,
    }
}

/// The model a landmark of `category` at `site` gets, in a town.
fn landmark_model<'a>(site: &Site, category: Category, set: &ModelSet<'a>) -> Option<&'a str> {
    path_of(provisional(
        site,
        category,
        landmark_in(GroupKind::Town),
        &Suits::default(),
        set,
        0,
    ))
}

#[test]
fn a_school_of_300_m2_gets_the_office_that_fits_not_the_school() {
    // the models of the game are far larger than the schools of the map: 2500 m² for 288 m² of ground
    let models = [
        model("school", Category::School, 50.0, 50.0),
        model("office", Category::Office, 18.0, 16.0),
    ];
    let set = ModelSet::new(&models);
    let small = site(1, (0.0, 0.0), 18.0, 16.0, &[("building", "school")]);
    assert_eq!(
        landmark_model(&small, Category::School, &set),
        Some("office")
    );
    // 1900 m² of ground is what the school's own model is for
    let large = site(2, (0.0, 0.0), 57.0, 33.0, &[("building", "school")]);
    assert_eq!(
        landmark_model(&large, Category::School, &set),
        Some("school")
    );
}

#[test]
fn a_school_with_nothing_under_the_limit_is_built_as_before() {
    let models = [model("school", Category::School, 50.0, 50.0)];
    let set = ModelSet::new(&models);
    // no office model to fall back on: the school is built as it always was
    let small = site(1, (0.0, 0.0), 18.0, 16.0, &[("building", "school")]);
    assert_eq!(
        landmark_model(&small, Category::School, &set),
        Some("school")
    );
}

#[test]
fn a_church_too_big_is_still_a_church() {
    let models = [model("church", Category::Church, 40.0, 30.0)];
    let set = ModelSet::new(&models);
    // 1200 m² for 150 m² of ground: a church is recognised for what it is
    let small = site(1, (0.0, 0.0), 15.0, 10.0, &[("building", "church")]);
    assert_eq!(
        landmark_model(&small, Category::Church, &set),
        Some("church")
    );
}

#[test]
fn a_clinic_of_250_m2_takes_a_school_that_fits() {
    let models = [
        model("hospital", Category::Hospital, 60.0, 50.0),
        model("school", Category::School, 16.0, 14.0),
    ];
    let set = ModelSet::new(&models);
    let small = site(1, (0.0, 0.0), 16.0, 14.0, &[("building", "clinic")]);
    assert_eq!(
        landmark_model(&small, Category::Hospital, &set),
        Some("school")
    );
}

#[test]
fn under_the_limit_a_school_is_chosen_like_a_house() {
    let mut models = [
        model("fits", Category::Office, 20.0, 15.0),
        model("better", Category::Office, 28.0, 21.0),
    ];
    models[1].weight = 10.0;
    let set = ModelSet::new(&models);
    // 300 m² of ground, so both office models are under the 2.0 times of a school, and what fits counts
    // before the better score
    let small = site(1, (0.0, 0.0), 20.0, 15.0, &[("building", "school")]);
    assert_eq!(landmark_model(&small, Category::School, &set), Some("fits"));
}

#[test]
fn a_city_model_goes_to_the_town_when_both_fit() {
    let mut models = [
        model("city", Category::House, 10.0, 8.0),
        model("village", Category::House, 10.0, 8.0),
        model("rural", Category::House, 10.0, 8.0),
    ];
    models[0].style = Style::City;
    models[1].style = Style::Village;
    models[2].style = Style::Rural;
    let set = ModelSet::new(&models);
    let house = plain(10.0, 8.0);
    for seed in 0..16 {
        let of = |group| {
            let found = provisional(
                &house,
                Category::House,
                main_in(group),
                &Suits::default(),
                &set,
                seed,
            );
            path_of(found).unwrap()
        };
        assert_eq!(of(GroupKind::Town), "city");
        assert_eq!(of(GroupKind::Village), "village");
        assert_eq!(of(GroupKind::Farm), "rural");
        assert!(["village", "rural"].contains(&of(GroupKind::Single)));
    }
}

#[test]
fn an_empty_category_uses_its_neighbour_and_then_none() {
    let models = [
        model("barn", Category::Barn, 10.0, 8.0),
        model("shed", Category::Shed, 4.0, 3.0),
    ];
    let set = ModelSet::new(&models);
    let of = |category| {
        let found = provisional(
            &plain(10.0, 8.0),
            category,
            village(),
            &Suits::default(),
            &set,
            0,
        );
        path_of(found)
    };
    assert_eq!(of(Category::Stable), Some("barn"));
    // the second neighbour
    assert_eq!(of(Category::Workshop), Some("barn"));
    assert_eq!(of(Category::Garage), Some("shed"));
    assert_eq!(of(Category::House), None);
    assert_eq!(of(Category::Office), None);
    assert_eq!(of(Category::Station), None);
    assert_eq!(
        neighbours(Category::Chapel),
        [Category::Church, Category::Hut]
    );
    assert_eq!(neighbours(Category::Station), []);
}

#[test]
fn special_is_never_chosen() {
    let mut models = vec![
        model("special", Category::Special, 10.0, 8.0),
        model("never", Category::House, 10.0, 8.0),
    ];
    models[1].weight = 0.0;
    let set = ModelSet::new(&models);
    let house = plain(10.0, 8.0);
    for category in [Category::Special, Category::House, Category::Office] {
        let found = provisional(&house, category, village(), &Suits::default(), &set, 0);
        assert_eq!(path_of(found), None, "{category:?}");
    }
    let larger = model("x", Category::Special, 20.0, 20.0);
    assert_eq!(path_of(smaller(&larger, &set)), None);
    assert_eq!(path_of(shorter(&larger, &set)), None);
}

/// The real building of the tests of what may stand in: 10 by 8 m.
fn a_wall() -> Rect {
    Rect {
        centre: (0.0, 0.0),
        along: (1.0, 0.0),
        half: (5.0, 4.0),
    }
}

#[test]
fn stand_ins_are_the_allowed_ones_the_largest_first() {
    // Ruling 63 against the real building, Ruling 64 for the order: the largest outline first, whatever the height
    let mut models = [
        // the model chosen first: 11 by 8.8 m, within the sides of the real building
        model("first", Category::House, 11.0, 8.8),
        // allowed, and taller than the first one: height is of no account
        model("eleven", Category::House, 11.0, 8.0),
        model("mid", Category::House, 9.0, 7.0),
        model("small", Category::House, 7.0, 5.6),
        // of the size of the first one, and of the size of one already in the list: left out
        model("nearly-first", Category::House, 10.7, 8.5),
        model("nearly-eleven", Category::House, 10.9, 7.9),
        // outside the limits: wider than 1.25 times the real building, and much too small
        model("too-wide", Category::House, 13.0, 7.0),
        model("too-small", Category::House, 4.0, 3.0),
        // not of the category
        model("other", Category::Chapel, 9.0, 7.0),
    ];
    models[1].shape.height = 9.0;
    let set = ModelSet::new(&models);
    let wall = a_wall();
    assert_eq!(
        paths(&stand_ins(&models[0], &wall, false, None, &set)),
        ["eleven", "mid", "small"]
    );
    // the order of the models counts for nothing
    let mut shuffled: Vec<BuildingModel> = models.to_vec();
    shuffled.reverse();
    shuffled.swap(1, 6);
    let other_set = ModelSet::new(&shuffled);
    let first = shuffled
        .iter()
        .find(|m| m.path == "first")
        .map(|m| m.path.clone())
        .unwrap_or_default();
    let same: Vec<&str> = stand_ins(
        shuffled
            .iter()
            .find(|m| m.path == first)
            .unwrap_or(&shuffled[0]),
        &wall,
        false,
        None,
        &other_set,
    )
    .iter()
    .map(|m| m.path.as_str())
    .collect();
    assert_eq!(same, ["eleven", "mid", "small"]);
    // a landmark has no lower limit
    assert_eq!(
        paths(&stand_ins(&models[0], &wall, true, None, &set)),
        ["eleven", "mid", "small", "too-small"]
    );
    // a real building without a size has no limits at all
    let nothing = Rect {
        centre: (0.0, 0.0),
        along: (1.0, 0.0),
        half: (0.0, 0.0),
    };
    assert_eq!(
        paths(&stand_ins(&models[0], &nothing, false, None, &set)),
        ["too-wide", "eleven", "mid", "small", "too-small"]
    );
    // nothing smaller and allowed: nothing to stand in
    assert_eq!(
        paths(&stand_ins(&models[3], &wall, false, None, &set)),
        Vec::<&str>::new()
    );
}

#[test]
fn a_smaller_model_is_the_next_by_area() {
    let models = [
        model("a", Category::Church, 30.0, 20.0),
        model("b", Category::Church, 20.0, 10.0),
        model("c", Category::Church, 10.0, 8.0),
        model("d", Category::Chapel, 25.0, 15.0),
    ];
    let set = ModelSet::new(&models);
    assert_eq!(path_of(smaller(&models[0], &set)), Some("b"));
    assert_eq!(path_of(smaller(&models[1], &set)), Some("c"));
    assert_eq!(path_of(smaller(&models[2], &set)), None);
}

#[test]
fn a_lower_barn_is_found_although_both_have_one_storey() {
    let mut models = [
        model("high", Category::Barn, 20.0, 10.0),
        model("low", Category::Barn, 19.0, 10.0),
        model("lowest", Category::Barn, 20.0, 10.0),
    ];
    models[0].shape.height = 9.0;
    models[1].shape.height = 7.0;
    models[2].shape.height = 4.0;
    let set = ModelSet::new(&models);
    assert_eq!(path_of(shorter(&models[0], &set)), Some("low"));
    assert_eq!(path_of(shorter(&models[1], &set)), Some("lowest"));
    assert_eq!(path_of(shorter(&models[2], &set)), None);
}

/// Five models alike and 40 houses in a line, 20 m apart.
fn alike() -> (Vec<BuildingModel>, Vec<Site>) {
    let models = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|p| model(p, Category::House, 10.0, 8.0))
        .collect();
    let sites = (0..40_u32)
        .map(|i| site(i64::from(i), (f64::from(i) * 20.0, 0.0), 10.0, 8.0, HOUSE))
        .collect();
    (models, sites)
}

fn first_choice<'a>(
    sites: &[Site],
    set: &ModelSet<'a>,
    seed: u64,
) -> Vec<(usize, &'a BuildingModel)> {
    sites
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let found = provisional(s, Category::House, village(), &Suits::default(), set, seed);
            (i, found.unwrap())
        })
        .collect()
}

fn paths<'a>(models: &[&'a BuildingModel]) -> Vec<&'a str> {
    models.iter().map(|m| m.path.as_str()).collect()
}

#[test]
fn another_seed_gives_other_ties() {
    let (models, sites) = alike();
    let set = ModelSet::new(&models);
    let of = |seed| {
        first_choice(&sites, &set, seed)
            .into_iter()
            .map(|(_, m)| m.path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(of(1), of(1));
    assert_ne!(of(1), of(2));
}

#[test]
fn neighbours_differ_when_a_similar_model_exists() {
    let (models, sites) = alike();
    let set = ModelSet::new(&models);
    let chosen = first_choice(&sites, &set, 0);
    let standing = vec![village(); sites.len()];
    let suits = vec![Suits::default(); sites.len()];
    let varied = vary(
        &chosen,
        &sites,
        &standing,
        &suits,
        &set,
        0,
        &mut |_, _, _| true,
    );
    for window in paths(&varied).windows(4) {
        let mut seen = window.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 4, "{window:?}");
    }
}

#[test]
fn vary_keeps_the_size_within_10_percent() {
    let models = [
        model("a", Category::House, 10.0, 8.0),
        model("long", Category::House, 11.1, 8.0),
        model("wide", Category::House, 10.0, 8.9),
        model("near", Category::House, 8.7, 10.9),
    ];
    let set = ModelSet::new(&models);
    let sites: Vec<Site> = (0..4)
        .map(|i| {
            site(
                i,
                (f64::from(u8::try_from(i).unwrap()) * 20.0, 0.0),
                10.0,
                8.0,
                HOUSE,
            )
        })
        .collect();
    let chosen: Vec<(usize, &BuildingModel)> = (0..4).map(|i| (i, &models[0])).collect();
    let standing = vec![village(); 4];
    let suits = vec![Suits::default(); 4];
    let varied = vary(
        &chosen,
        &sites,
        &standing,
        &suits,
        &set,
        0,
        &mut |_, _, _| true,
    );
    assert_eq!(paths(&varied), ["a", "near", "a", "a"]);
    // and only where it fits
    let mut asked = Vec::new();
    let varied = vary(
        &chosen,
        &sites,
        &standing,
        &suits,
        &set,
        0,
        &mut |i, now, instead| {
            asked.push((i, now.path.clone(), instead.path.clone()));
            false
        },
    );
    assert_eq!(paths(&varied), ["a", "a", "a", "a"]);
    assert_eq!(asked[0], (1, "a".to_string(), "near".to_string()));
    assert_eq!(asked.len(), 3);
}

#[test]
fn row_houses_and_landmarks_keep_their_model() {
    let models = [
        model("a", Category::House, 10.0, 8.0),
        model("b", Category::House, 10.0, 8.0),
        model("r", Category::RowHouse, 10.0, 8.0),
        model("s", Category::RowHouse, 10.0, 8.0),
    ];
    let set = ModelSet::new(&models);
    let sites: Vec<Site> = (0..3)
        .map(|i| {
            site(
                i,
                (0.0, f64::from(u8::try_from(i).unwrap()) * 20.0),
                10.0,
                8.0,
                HOUSE,
            )
        })
        .collect();
    let chosen = [(0, &models[2]), (1, &models[2]), (2, &models[0])];
    let mut standing = vec![village(); 3];
    let suits = vec![Suits::default(); 3];
    let varied = vary(
        &chosen,
        &sites,
        &standing,
        &suits,
        &set,
        0,
        &mut |_, _, _| true,
    );
    assert_eq!(paths(&varied), ["r", "r", "a"]);
    let chosen = [(0, &models[0]), (1, &models[0])];
    standing[1].role = Role::Landmark;
    let varied = vary(
        &chosen,
        &sites,
        &standing,
        &suits,
        &set,
        0,
        &mut |_, _, _| true,
    );
    assert_eq!(paths(&varied), ["a", "a"]);
}

#[test]
fn the_choice_does_not_depend_on_the_order() {
    let (mut models, sites) = alike();
    let standing = vec![village(); sites.len()];
    let suits = vec![Suits::default(); sites.len()];
    let run = |models: &[BuildingModel], reverse: bool| {
        let set = ModelSet::new(models);
        let mut chosen = first_choice(&sites, &set, 7);
        if reverse {
            chosen.reverse();
        }
        let varied = vary(
            &chosen,
            &sites,
            &standing,
            &suits,
            &set,
            7,
            &mut |_, _, _| true,
        );
        let mut by_site: Vec<(usize, String)> = chosen
            .iter()
            .zip(varied)
            .map(|(&(i, _), m)| (i, m.path.clone()))
            .collect();
        by_site.sort();
        by_site
    };
    let forward = run(&models, false);
    assert_eq!(forward, run(&models, true));
    models.reverse();
    assert_eq!(forward, run(&models, false));
}

#[test]
fn a_station_is_one_whatever_else_it_is_and_gets_no_other_model() {
    let mut map = Map::new(0.5);
    let tags: &[&[(&str, &str)]] = &[
        &[("building", "yes"), ("railway", "station")],
        &[("building", "yes"), ("railway", "halt")],
        &[
            ("building", "hotel"),
            ("railway", "station"),
            ("shop", "kiosk"),
        ],
        &[("building", "house"), ("railway", "station")],
    ];
    for (i, tags) in tags.iter().enumerate() {
        let i = u32::try_from(i).unwrap();
        map.house(
            i64::from(i) + 1,
            (100.0 * f64::from(i), 0.0),
            10.0,
            8.0,
            tags,
        );
    }
    let read = map.read();
    let found = groups(&read.sites, map.scale());
    let roles = roles(&read.sites, &found, map.scale());
    let models = [model("house", Category::House, 10.0, 8.0)];
    let set = ModelSet::new(&models);
    for (site, &role) in read.sites.iter().zip(&roles) {
        let wanted = category(site, GroupKind::Village, role, false, false);
        let standing = Standing {
            group: GroupKind::Village,
            role,
        };
        assert_eq!(role, Role::Landmark);
        assert_eq!(wanted, Category::Station, "{:?}", site.tags);
        assert_eq!(
            path_of(provisional(
                site,
                wanted,
                standing,
                &Suits::default(),
                &set,
                0
            )),
            None
        );
    }
}

#[test]
fn a_public_building_is_what_its_use_says() {
    for value in ["public", "civic", "commercial"] {
        let of = |more: &[(&str, &str)]| {
            let mut tags = vec![("building", value)];
            tags.extend_from_slice(more);
            in_village(&site(1, (0.0, 0.0), 10.0, 8.0, &tags))
        };
        assert_eq!(of(&[]), Category::Office, "{value}");
        assert_eq!(of(&[("amenity", "school")]), Category::School, "{value}");
        assert_eq!(of(&[("shop", "bakery")]), Category::Shop, "{value}");
        assert_eq!(of(&[("amenity", "bench")]), Category::Office, "{value}");
    }
    let tags = [("building", "house"), ("amenity", "school")];
    assert_eq!(
        in_village(&site(1, (0.0, 0.0), 10.0, 8.0, &tags)),
        Category::House
    );
}

#[test]
fn a_shorter_model_is_not_larger_when_one_is_not() {
    let mut models = [
        model("present", Category::Barn, 20.0, 10.0),
        model("long", Category::Barn, 25.0, 8.0),
        model("wide", Category::Barn, 18.0, 13.0),
        model("small", Category::Barn, 18.0, 10.0),
    ];
    for (model, height) in models.iter_mut().zip([9.0, 8.0, 7.0, 5.0]) {
        model.shape.height = height;
    }
    let set = ModelSet::new(&models);
    assert_eq!(path_of(shorter(&models[0], &set)), Some("small"));
    // nothing is as small: then any lower one, the highest first
    assert_eq!(path_of(shorter(&models[3], &set)), None);
    let set = ModelSet::new(&models[..3]);
    assert_eq!(path_of(shorter(&models[0], &set)), Some("long"));
}

/// Whether the first of two sites of a town touches the other, which has the role `other`. Positions are real.
fn touch(a: Site, b: Site, other: Role) -> Vec<bool> {
    let scale = Map::new(0.5).project.scale;
    let sites: Vec<Site> = [a, b]
        .into_iter()
        .map(|mut s| {
            s.rect.centre = (s.rect.centre.0 * 0.5, s.rect.centre.1 * 0.5);
            s
        })
        .collect();
    let groups = [Group {
        kind: GroupKind::Town,
        members: vec![0, 1],
    }];
    touching(&sites, &groups, &[Role::Main, other], &scale)
}

#[test]
fn houses_touch_at_a_corner_and_turned() {
    let at = |x: f64, y: f64| site(1, (x, y), 10.0, 10.0, HOUSE);
    // corner to corner: 0.28 m and 0.57 m
    assert_eq!(
        touch(at(0.0, 0.0), at(10.2, 10.2), Role::Main),
        [true, true]
    );
    assert_eq!(
        touch(at(0.0, 0.0), at(10.4, 10.4), Role::Main),
        [false, false]
    );
    // turned by 45 degrees its corner reaches 7.07 m: 0.33 m and 0.63 m to the wall
    let mut turned = at(0.0, 0.0);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    turned.rect.along = (half, half);
    assert_eq!(
        touch(turned.clone(), at(12.4, 0.0), Role::Main),
        [true, true]
    );
    assert_eq!(touch(turned, at(12.7, 0.0), Role::Main), [false, false]);
}

#[test]
fn only_main_buildings_touch() {
    let at = |x: f64| site(1, (x, 0.0), 10.0, 10.0, HOUSE);
    for other in [Role::Outbuilding, Role::Landmark] {
        assert_eq!(touch(at(0.0), at(10.2), other), [false, false], "{other:?}");
    }
}

/// What a building with these tags of `area` real square metres is, in a village.
fn of_area(tags: &[(&str, &str)], area: f64) -> Category {
    in_village(&site(1, (0.0, 0.0), area / 10.0, 10.0, tags))
}

#[test]
fn a_stately_castle_is_a_palace() {
    for tags in [
        &[
            ("building", "yes"),
            ("historic", "castle"),
            ("castle_type", "stately"),
        ][..],
        &[("building", "yes"), ("castle_type", "palace")],
        &[("building", "house"), ("castle_type", "manor")],
    ] {
        assert_eq!(of_area(tags, 500.0), Category::Palace, "{tags:?}");
    }
}

#[test]
fn a_castle_without_a_type_is_a_palace() {
    for tags in [
        &[("building", "castle")][..],
        &[("building", "palace")],
        &[("building", "yes"), ("historic", "castle")],
        &[("building", "yes"), ("historic", "manor")],
        &[("building", "yes"), ("historic", "palace")],
        // no type at all
        &[("building", "castle"), ("castle_type", "no")],
    ] {
        assert_eq!(of_area(tags, 500.0), Category::Palace, "{tags:?}");
    }
}

#[test]
fn a_fortress_and_a_ruin_are_castles() {
    for tags in [
        &[("building", "castle"), ("castle_type", "defensive")][..],
        &[("building", "yes"), ("castle_type", "fortress")],
        &[("building", "yes"), ("castle_type", "something")],
        &[("building", "yes"), ("historic", "fort")],
        &[("building", "yes"), ("historic", "tower_house")],
        &[("building", "castle"), ("historic", "fort")],
        // a ruin, also of a palace
        &[("building", "ruins"), ("castle_type", "stately")],
        &[("building", "palace"), ("ruins", "yes")],
        &[
            ("building", "yes"),
            ("historic", "ruins"),
            ("castle_type", "palace"),
        ],
        &[("building", "castle"), ("historic", "ruins")],
    ] {
        assert_eq!(of_area(tags, 500.0), Category::Castle, "{tags:?}");
    }
}

#[test]
fn a_ruin_without_a_castle_tag_gets_no_model() {
    let models = [
        model("a", Category::Castle, 12.0, 10.0),
        model("b", Category::House, 12.0, 10.0),
    ];
    let set = ModelSet::new(&models);
    for tags in [
        &[("building", "ruins")][..],
        &[("building", "yes"), ("historic", "ruins")],
        &[("building", "house"), ("ruins", "yes")],
        &[("building", "church"), ("historic", "ruins")],
    ] {
        // however large
        for area in [50.0, 5000.0] {
            let got = of_area(tags, area);
            assert_eq!(got, Category::Special, "{tags:?} {area}");
            let found = provisional(
                &plain(10.0, 10.0),
                got,
                village(),
                &Suits::default(),
                &set,
                0,
            );
            assert_eq!(path_of(found), None);
        }
    }
    assert_eq!(
        of_area(&[("building", "yes"), ("ruins", "no")], 90.0),
        Category::House
    );
}

#[test]
fn a_ruin_that_was_a_castle_is_a_castle() {
    for tags in [
        &[("building", "ruins"), ("castle_type", "stately")][..],
        &[("building", "ruins"), ("historic", "castle")],
        &[("building", "ruins"), ("historic", "manor")],
        &[("building", "castle"), ("historic", "ruins")],
        &[("building", "palace"), ("ruins", "yes")],
        &[
            ("building", "yes"),
            ("historic", "ruins"),
            ("castle_type", "palace"),
        ],
        &[
            ("building", "yes"),
            ("historic", "tower_house"),
            ("ruins", "yes"),
        ],
    ] {
        for area in [50.0, 500.0] {
            assert_eq!(of_area(tags, area), Category::Castle, "{tags:?} {area}");
        }
    }
}

#[test]
fn a_palace_with_a_school_in_it_stays_a_palace() {
    for (key, value) in [
        ("amenity", "school"),
        ("amenity", "hospital"),
        ("amenity", "townhall"),
        ("tourism", "hotel"),
        ("building", "school"),
    ] {
        let mut tags = vec![("building", "yes"), ("castle_type", "stately")];
        if key == "building" {
            tags.remove(0);
        }
        tags.push((key, value));
        assert_eq!(of_area(&tags, 500.0), Category::Palace, "{key}={value}");
    }
}

#[test]
fn a_chapel_of_a_castle_stays_a_chapel() {
    for (building, expected) in [
        ("chapel", Category::Chapel),
        ("church", Category::Church),
        ("cathedral", Category::Church),
    ] {
        let tags = [("building", building), ("historic", "castle")];
        assert_eq!(of_area(&tags, 500.0), expected, "{building}");
    }
    // and a station its station
    for tags in [
        [("building", "castle"), ("railway", "station")],
        [("building", "train_station"), ("historic", "castle")],
    ] {
        assert_eq!(of_area(&tags, 500.0), Category::Station, "{tags:?}");
    }
}

#[test]
fn castles_and_palaces_are_landmarks_and_bare_ruins_are_not() {
    let mut map = Map::new(0.5);
    let tags: &[&[(&str, &str)]] = &[
        &[("building", "palace")],
        &[("building", "yes"), ("castle_type", "defensive")],
        &[("building", "ruins"), ("historic", "castle")],
        &[("building", "yes"), ("historic", "ruins")],
        &[("building", "school"), ("ruins", "yes")],
    ];
    for (i, tags) in (0..).zip(tags) {
        let at = (200.0 * f64::from(u32::try_from(i).unwrap()), 0.0);
        map.house(i + 1, at, 20.0, 10.0, tags);
    }
    assert_eq!(
        roles_of(&map),
        [
            Role::Landmark,
            Role::Landmark,
            Role::Landmark,
            Role::Main,
            Role::Main
        ]
    );
}

#[test]
fn building_ruins_is_read_only_with_a_castle_tag() {
    let mut map = Map::new(0.5);
    let tags: &[&[(&str, &str)]] = &[
        &[("building", "ruins")],
        &[
            ("building", "ruins"),
            ("historic", "ruins"),
            ("ruins", "yes"),
        ],
        &[("building", "ruins"), ("castle_type", "no")],
        &[("building", "ruins"), ("castle_type", "defensive")],
        &[("building", "ruins"), ("historic", "castle")],
        &[("building", "ruins"), ("historic", "fort")],
    ];
    for (i, tags) in (0..).zip(tags) {
        let at = (200.0 * f64::from(u32::try_from(i).unwrap()), 0.0);
        map.house(i + 1, at, 20.0, 10.0, tags);
    }
    let read = map.read();
    assert_eq!(
        ids(&read),
        [BuildingId::Way(4), BuildingId::Way(5), BuildingId::Way(6)]
    );
    assert_eq!(read.skipped.kind, 3);
}

#[test]
fn the_group_distance_can_be_given_from_outside() {
    let mut map = Map::new(0.5);
    // 44 m apart in reality
    map.house(1, (0.0, 0.0), 12.0, 10.0, HOUSE);
    map.house(2, (44.0, 0.0), 12.0, 10.0, HOUSE);
    let read = map.read();
    assert_eq!(groups_at(&read.sites, map.scale(), 40.0).len(), 2);
    assert_eq!(groups_at(&read.sites, map.scale(), 45.0).len(), 1);
    assert_eq!(groups_at(&read.sites, map.scale(), 60.0).len(), 1);
    // the constant one is the one at 51 m, and gives what `groups` gives
    assert_eq!(
        groups_at(&read.sites, map.scale(), GROUP_M),
        groups(&read.sites, map.scale())
    );
}

#[test]
fn two_centres_a_tenth_of_a_millimetre_apart_are_two_groups() {
    // the search of the groups goes over cells of a millimetre at least, so that their numbers stay small; a distance
    // under that is still a distance: the public contract is the distance, not the cell
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    let apart = |east: f64| site(1, (east, 0.0), 10.0, 8.0, HOUSE);
    let two = [apart(0.0), apart(0.0005)];
    assert_eq!(groups_at(&two, &scale, 0.0001).len(), 2);
    // and over their distance they are one group, as for any other
    assert_eq!(groups_at(&two, &scale, 0.001).len(), 1);
    // a chain of three 0.0004 m apart is three groups at 0.0001 and one at 0.0005
    let three = [apart(0.0), apart(0.0004), apart(0.0008)];
    assert_eq!(groups_at(&three, &scale, 0.0001).len(), 3);
    assert_eq!(groups_at(&three, &scale, 0.0005).len(), 1);
    // two of one cell apart from each other, and the third beside the second in the next cell
    let across = [apart(0.0), apart(0.000_65), apart(0.000_72)];
    let members: Vec<Vec<usize>> = groups_at(&across, &scale, 0.0001)
        .into_iter()
        .map(|group| group.members)
        .collect();
    assert_eq!(members, [vec![0], vec![1, 2]]);
}

#[test]
fn two_houses_50_m_apart_are_one_group_and_52_m_apart_are_two() {
    assert_eq!(GROUP_M, 51.0, "the constant of the maintainer, 2026-12-28");
    let group_of = |apart: f64| {
        let mut map = Map::new(0.5);
        map.house(1, (0.0, 0.0), 12.0, 10.0, HOUSE);
        map.house(2, (apart, 0.0), 12.0, 10.0, HOUSE);
        let read = map.read();
        groups(&read.sites, map.scale()).len()
    };
    assert_eq!(group_of(50.0), 1, "50 m apart");
    assert_eq!(group_of(52.0), 2, "52 m apart");
}

#[test]
fn two_members_of_a_group_part_at_the_weakest_link_between_them() {
    let mut map = Map::new(0.5);
    // a chain of 40 m and 25 m in reality: one group at 51 m
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (40.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(3, (65.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let found = groups(&read.sites, map.scale());
    assert_eq!(found.len(), 1);
    let of = &found[0].members;
    let end = |a, b| {
        let apart = apart_m(&read.sites, of, a, b, map.scale());
        (apart * 100.0).round() / 100.0
    };
    // by the index of the site, in the order of the ids
    assert_eq!(of.len(), 3);
    assert_eq!(end(0, 1), 40.0);
    assert_eq!(end(1, 2), 25.0);
    // the way from the first to the last goes over the long link, not the direct one of 65 m
    assert_eq!(end(0, 2), 40.0);
    assert_eq!(groups_at(&read.sites, map.scale(), 40.1).len(), 1);
    assert_eq!(groups_at(&read.sites, map.scale(), 39.9).len(), 2);
    assert_eq!(groups_at(&read.sites, map.scale(), 24.9).len(), 3);
    // a building that is no member has no distance to part at
    assert_eq!(apart_m(&read.sites, &[0], 0, 0, map.scale()), 0.0);
}

#[test]
fn a_bare_ruin_does_not_count_for_the_size_of_its_group() {
    let mut map = Map::new(0.5);
    for (i, tags) in [
        &[("building", "house")][..],
        &[("building", "house")],
        &[("building", "yes"), ("historic", "ruins")],
        &[("building", "yes"), ("ruins", "yes")],
    ]
    .into_iter()
    .enumerate()
    {
        let i = u32::try_from(i).unwrap();
        map.house(
            i64::from(i) + 1,
            (30.0 * f64::from(i), 0.0),
            10.0,
            8.0,
            tags,
        );
    }
    let read = map.read();
    let found = groups(&read.sites, map.scale());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].members.len(), 4);
    assert_eq!(found[0].kind, GroupKind::Single);
}

#[test]
fn a_double_hands_over_the_castle_type_and_the_ruin() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 20.0, 10.0, &[("building", "yes")]);
    map.house(
        2,
        (0.0, 0.0),
        20.0,
        10.0,
        &[
            ("building", "yes"),
            ("castle_type", "stately"),
            ("ruins", "yes"),
        ],
    );
    let read = map.read();
    assert_eq!(read.sites.len(), 1);
    assert_eq!(read.sites[0].tags.get("castle_type").unwrap(), "stately");
    assert_eq!(read.sites[0].tags.get("ruins").unwrap(), "yes");
}

/// A model of `width` along the row and `depth` across, long side along its x axis as those of the game.
fn palace_model(path: &str, size: PalaceSize, width: f64, depth: f64) -> BuildingModel {
    let mut m = model(path, Category::RowHouse, width, depth);
    m.shape.rect.along = (1.0, 0.0);
    m.palace = Some(size);
    m
}

/// The three models of the shipped tag file, with sizes a little different from each other.
fn palace_models() -> [BuildingModel; 3] {
    [
        palace_model("f8", PalaceSize::Big, 20.04, 10.09),
        palace_model("f9", PalaceSize::Big, 20.0, 10.17),
        palace_model("h", PalaceSize::Small, 22.0, 18.0),
    ]
}

/// A stately castle of `long` by `short` real metres.
fn castle_site(long: f64, short: f64) -> Site {
    site(1, (0.0, 0.0), long, short, &[("building", "castle")])
}

fn at_half_scale() -> Scale {
    Map::new(0.5).scale().clone()
}

fn part_paths<'a>(parts: &[Part<'a>]) -> Vec<&'a str> {
    parts.iter().map(|p| p.model.path.as_str()).collect()
}

/// The length of a part along and across the row, by the turn it has.
fn part_size(part: &Part) -> (f64, f64) {
    let (long, short) = part.model.shape.rect.half;
    (2.0 * long, 2.0 * short)
}

#[test]
fn a_big_palace_is_a_row_wall_to_wall() {
    let models = palace_models();
    let set = ModelSet::new(&models);
    // 142 x 43 m real: 71 m on the map
    let parts = palace(&castle_site(142.0, 43.0), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["f8", "f9", "f8"]);
    for pair in parts.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let gap = (b.along - part_size(b).0 / 2.0) - (a.along + part_size(a).0 / 2.0);
        assert!(gap.abs() <= 0.05, "{gap}");
    }
    let first = &parts[0];
    for part in &parts {
        // the same way round, and the front walls in one line
        assert!((part.yaw - first.yaw).abs() < 1e-9);
        let front = part.across - part_size(part).1 / 2.0;
        assert!((front - (first.across - part_size(first).1 / 2.0)).abs() <= 0.05);
    }
    // their own x axis runs along the row
    assert!(first.yaw.abs() < 1e-9);
    let rect = whole(&parts).unwrap();
    assert!((rect.half.0 - 30.04).abs() < 1e-6, "{rect:?}");
    assert!((rect.half.1 - 10.17 / 2.0).abs() < 1e-6, "{rect:?}");
    assert!(rect.centre.0.abs() < 1e-9 && rect.centre.1.abs() < 1e-9);
    let left = parts[0].along - part_size(&parts[0]).0 / 2.0;
    assert!((left + rect.half.0).abs() < 1e-6);
}

#[test]
fn a_big_palace_of_80_m_at_half_scale_has_two_parts() {
    let models = palace_models();
    let set = ModelSet::new(&models);
    // 1600 m2; 40 m on the map is a hair short of the two, which is the least there is
    let parts = palace(&castle_site(80.0, 20.0), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["f8", "f8"]);
    // never more than three
    let parts = palace(&castle_site(400.0, 20.0), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["f8", "f9", "f8"]);
    // one kind alone is repeated
    let set = ModelSet::new(&models[1..]);
    let parts = palace(&castle_site(142.0, 43.0), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["f9", "f9", "f9"]);
}

#[test]
fn a_small_palace_is_one_house() {
    let models = palace_models();
    let set = ModelSet::new(&models);
    // 760 m2
    let parts = palace(&castle_site(40.0, 19.0), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["h"]);
    assert!(parts[0].along.abs() < 1e-9 && parts[0].across.abs() < 1e-9);
    assert_eq!(whole(&parts).unwrap().half, (11.0, 9.0));
    // the area decides, from 1500 m2
    let parts = palace(&castle_site(75.0, 19.9), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["h"]);
    let parts = palace(&castle_site(75.0, 20.0), &at_half_scale(), &set);
    assert_eq!(part_paths(&parts).len(), 2);
}

/// The three of the models above are 60.08 m on the map, and may be 0.5 m longer than the building.
#[test]
fn a_row_may_be_half_a_metre_longer_than_the_building() {
    let models = palace_models();
    let set = ModelSet::new(&models);
    for (map_long, parts) in [
        (59.5, 2),
        (59.57, 2),
        (59.59, 3),
        (60.0, 3),
        (60.08, 3),
        (61.0, 3),
    ] {
        let found = palace(&castle_site(2.0 * map_long, 43.0), &at_half_scale(), &set);
        assert_eq!(found.len(), parts, "{map_long}");
    }
}

#[test]
fn an_outbuilding_with_a_castle_tag_stays_what_its_building_tag_says() {
    for (building, expected) in [
        ("garage", Category::Garage),
        ("garages", Category::Garage),
        ("shed", Category::Shed),
        ("barn", Category::Barn),
        ("stable", Category::Stable),
        ("cowshed", Category::Workshop),
        ("farm_auxiliary", Category::Workshop),
    ] {
        for extra in [
            ("historic", "castle"),
            ("historic", "manor"),
            ("historic", "palace"),
            ("castle_type", "defensive"),
            ("castle_type", "stately"),
        ] {
            let tags = [("building", building), extra];
            assert_eq!(of_area(&tags, 90.0), expected, "{tags:?}");
        }
        // a ruin of one too
        let tags = [
            ("building", building),
            ("historic", "castle"),
            ("ruins", "yes"),
        ];
        assert_eq!(of_area(&tags, 90.0), expected, "{tags:?}");
    }
}

#[test]
fn an_outbuilding_with_a_castle_tag_is_no_landmark() {
    let mut map = Map::new(0.5);
    let tags: &[&[(&str, &str)]] = &[
        &[("building", "garage"), ("historic", "castle")],
        &[("building", "barn"), ("castle_type", "stately")],
        &[("building", "shed"), ("historic", "manor")],
        &[("building", "stable"), ("historic", "palace")],
    ];
    for (i, tags) in (0..).zip(tags) {
        let at = (200.0 * f64::from(u32::try_from(i).unwrap()), 0.0);
        map.house(i + 1, at, 20.0, 10.0, tags);
    }
    assert_eq!(
        roles_of(&map),
        [Role::Outbuilding, Role::Main, Role::Outbuilding, Role::Main]
    );
}

#[test]
fn a_palace_gets_smaller_part_by_part() {
    let models = palace_models();
    let set = ModelSet::new(&models);
    let three = palace(&castle_site(142.0, 43.0), &at_half_scale(), &set);
    let two = smaller_palace(&three, &set);
    assert_eq!(part_paths(&two), ["f8", "f8"]);
    assert!((whole(&two).unwrap().half.0 - 20.04).abs() < 1e-6);
    let one = smaller_palace(&two, &set);
    assert_eq!(part_paths(&one), ["h"]);
    assert_eq!(smaller_palace(&one, &set).len(), 0);
    assert_eq!(smaller_palace(&[], &set).len(), 0);
}

#[test]
fn without_the_models_a_palace_has_none() {
    let site = castle_site(142.0, 43.0);
    let small_site = castle_site(40.0, 19.0);
    let [f8, _, h] = palace_models();
    let small = [h];
    let big = [f8];
    assert_eq!(
        palace(&site, &at_half_scale(), &ModelSet::new(&small)).len(),
        0
    );
    assert_eq!(
        palace(&small_site, &at_half_scale(), &ModelSet::new(&big)).len(),
        0
    );
    assert_eq!(
        palace(&site, &at_half_scale(), &ModelSet::new(&[])).len(),
        0
    );
    assert!(whole(&[]).is_none());
    // and a model of the category is not one by itself
    let tagged = [model("p", Category::Palace, 20.0, 10.0)];
    let set = ModelSet::new(&tagged);
    let found = provisional(
        &site,
        Category::Palace,
        village(),
        &Suits::default(),
        &set,
        0,
    );
    assert_eq!(path_of(found), None);
    assert_eq!(palace(&site, &at_half_scale(), &set).len(), 0);
}

#[test]
fn values_that_are_no_numbers_do_no_harm() {
    let mut models = palace_models().to_vec();
    models.push(palace_model("a-nan", PalaceSize::Big, f64::NAN, 10.0));
    models.push(palace_model(
        "b-inf",
        PalaceSize::Small,
        f64::INFINITY,
        10.0,
    ));
    let set = ModelSet::new(&models);
    let mut site = castle_site(142.0, 43.0);
    site.area_m2 = f64::NAN;
    let parts = palace(&site, &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["h"]);
    let mut site = castle_site(f64::NAN, 43.0);
    site.area_m2 = 3000.0;
    let parts = palace(&site, &at_half_scale(), &set);
    assert_eq!(part_paths(&parts), ["f8", "f8"]);
    let mut scale = at_half_scale();
    scale.horizontal = f64::NAN;
    let parts = palace(&castle_site(142.0, 43.0), &scale, &set);
    assert_eq!(part_paths(&parts), ["f8", "f8"]);
    for part in parts {
        assert!(part.along.is_finite() && part.across.is_finite() && part.yaw.is_finite());
    }
    let ruin = [("building", "ruins")];
    assert_eq!(of_area(&ruin, f64::NAN), Category::Special);
}

#[test]
fn variety_leaves_castles_and_palaces_alone() {
    let models = [
        model("a", Category::Castle, 10.0, 8.0),
        model("b", Category::Castle, 10.0, 8.0),
    ];
    let set = ModelSet::new(&models);
    let sites = [plain(10.0, 8.0), site(2, (20.0, 0.0), 10.0, 8.0, HOUSE)];
    let standing = [village(), village()];
    let suits = [Suits::default(), Suits::default()];
    let chosen = [(0, &models[0]), (1, &models[0])];
    let varied = vary(
        &chosen,
        &sites,
        &standing,
        &suits,
        &set,
        0,
        &mut |_, _, _| true,
    );
    assert_eq!(paths(&varied), ["a", "a"]);
}

/// A palace with a courtyard open to one side fills little of the rectangle around it: the row goes by that one.
#[test]
fn the_row_goes_by_the_long_side_of_the_outline() {
    let mut map = Map::new(0.5);
    // a U of 142 x 43 m real with wings of 12 m
    map.way(
        1,
        &[
            (-71.0, -20.0),
            (71.0, -20.0),
            (71.0, 23.0),
            (59.0, 23.0),
            (59.0, -8.0),
            (-59.0, -8.0),
            (-59.0, 23.0),
            (-71.0, 23.0),
        ],
        &[("building", "castle")],
    );
    let read = map.read();
    let site = &read.sites[0];
    assert!((site.long_m - 142.0).abs() < 1.0, "{}", site.long_m);
    assert!(site.rect.half.0 * 2.0 < 120.0, "{:?}", site.rect);
    let models = palace_models();
    let set = ModelSet::new(&models);
    assert_eq!(part_paths(&palace(site, map.scale(), &set)).len(), 3);
}

// --- the user's edits and wanted buildings (design 6.9) -----------------------------------------------------

/// A building edit as `edits/objects.toml` pins it: the building, the model and place it was made with, and what was
/// done.
fn user_edit(building: BuildingId, model: &str, edit: Override) -> PinnedEdit {
    PinnedEdit {
        id: building.object(),
        generated_model: model.to_string(),
        generated_at: (0.0, 0.0),
        generated_yaw: 0.0,
        edit,
    }
}

/// Every model is in an archive.
fn all_models(_: &str) -> bool {
    true
}

/// The edit of a building that was moved to `at` and turned to `yaw`.
fn moved(building: BuildingId, model: &str, at: (f64, f64), yaw: f64) -> PinnedEdit {
    user_edit(
        building,
        model,
        Override::Moved {
            x: at.0,
            y: at.1,
            yaw,
        },
    )
}

/// The edit of a building that was replaced by `model`.
fn replaced(building: BuildingId, model: &str) -> PinnedEdit {
    user_edit(
        building,
        "dz/house_generated.p3d",
        Override::Replaced {
            model: model.to_string(),
        },
    )
}

/// The edit of a building that was deleted.
fn deleted(building: BuildingId) -> PinnedEdit {
    user_edit(building, "dz/house_generated.p3d", Override::Deleted)
}

/// The `Put` of `by_id`: where the building stands, its turn and its model; `None` when it is something else.
fn put(found: &UserSites, building: BuildingId) -> Option<(Point, f64, String)> {
    match found.by_id.get(&building) {
        Some(UserSite::Put { at, yaw, model }) => Some((*at, *yaw, model.clone())),
        Some(UserSite::Gone | UserSite::Wanted) | None => None,
    }
}

#[test]
fn an_edit_survives_another_model_and_density() {
    let mut map = Map::new(0.5);
    map.house(1234, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let building = BuildingId::Way(1234);
    // the edit was pinned with another model, 50 m from where the building is: buildings match by id alone, so the
    // model and the place of the pin say nothing
    let edit = moved(building, "dz/other_house.p3d", (30.0, -40.0), 90.0);
    assert!(
        (edit.generated_at.0 - 0.0).abs() < 1.0,
        "the pin is far from the building"
    );
    let found = user_sites(&[edit], &[], &read.sites, &all_models);
    let (at, yaw, model) = put(&found, building).expect("the building is put");
    assert_eq!(at.0.to_bits(), 30.0_f64.to_bits());
    assert_eq!(at.1.to_bits(), (-40.0_f64).to_bits());
    assert_eq!(yaw.to_bits(), 90.0_f64.to_bits());
    assert_eq!(model, "dz/other_house.p3d");
    assert_eq!(found.applied, [building.object()]);
    assert_eq!((found.orphans, found.missing), (Vec::new(), Vec::new()));

    // and a replaced one stands at the place of the pin unless it was moved
    let found = user_sites(
        &[replaced(building, "dz/new_house.p3d")],
        &[],
        &read.sites,
        &all_models,
    );
    let (at, _, model) = put(&found, building).expect("the building is put");
    assert_eq!(model, "dz/new_house.p3d");
    assert_eq!(at.0.to_bits(), 0.0_f64.to_bits());
    assert_eq!(at.1.to_bits(), 0.0_f64.to_bits());
}

#[test]
fn a_way_and_a_relation_with_one_number_are_not_mixed_up() {
    let mut map = Map::new(0.5);
    map.house(7, (0.0, 0.0), 12.0, 10.0, HOUSE);
    // a relation with the same number, around a courtyard of its own and far away from the way
    map.house(8, (200.0, 0.0), 30.0, 30.0, &[]);
    map.house(9, (200.0, 0.0), 10.0, 10.0, &[]);
    map.relation(7, 8, Some(9), HOUSE);
    let read = map.read();
    assert_eq!(ids(&read), [BuildingId::Way(7), BuildingId::Relation(7)]);

    let found = user_sites(
        &[moved(BuildingId::Way(7), "dz/house.p3d", (5.0, 5.0), 10.0)],
        &[],
        &read.sites,
        &all_models,
    );
    assert!(put(&found, BuildingId::Way(7)).is_some(), "the way is put");
    assert!(
        !found.by_id.contains_key(&BuildingId::Relation(7)),
        "the way's edit took the relation"
    );
    assert_eq!(found.by_id.len(), 1);

    // the other way round too
    let found = user_sites(
        &[deleted(BuildingId::Relation(7))],
        &[],
        &read.sites,
        &all_models,
    );
    assert_eq!(
        found.by_id.get(&BuildingId::Relation(7)),
        Some(&UserSite::Gone)
    );
    assert!(!found.by_id.contains_key(&BuildingId::Way(7)));
}

#[test]
fn a_deleted_building_is_not_chosen() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (100.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    // a deletion of a building OpenStreetMap no longer has is silent: there is nothing to keep
    let found = user_sites(
        &[deleted(BuildingId::Way(1)), deleted(BuildingId::Way(99))],
        &[],
        &read.sites,
        &all_models,
    );
    assert_eq!(found.by_id.get(&BuildingId::Way(1)), Some(&UserSite::Gone));
    assert!(!found.by_id.contains_key(&BuildingId::Way(99)));
    assert!(!found.by_id.contains_key(&BuildingId::Way(2)));
    assert_eq!(found.applied, [BuildingId::Way(1).object()]);
    assert_eq!((found.orphans, found.missing), (Vec::new(), Vec::new()));
}

#[test]
fn a_wanted_building_is_a_landmark() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    // the stage reads the wish and counts it like a landmark in choosing and placing (Task 14)
    let found = user_sites(
        &[],
        &[BuildingId::Way(1).object()],
        &read.sites,
        &all_models,
    );
    assert_eq!(
        found.by_id.get(&BuildingId::Way(1)),
        Some(&UserSite::Wanted)
    );
    assert_eq!((found.orphans, found.missing), (Vec::new(), Vec::new()));
    // a wish leaves an edit of the same building alone: the edit is what the user did to a building that was built
    let found = user_sites(
        &[moved(BuildingId::Way(1), "dz/house.p3d", (5.0, 5.0), 0.0)],
        &[BuildingId::Way(1).object()],
        &read.sites,
        &all_models,
    );
    let (at, _, _) = put(&found, BuildingId::Way(1)).expect("the building is put");
    assert_eq!(at.0.to_bits(), 5.0_f64.to_bits());
    let found = user_sites(
        &[deleted(BuildingId::Way(1))],
        &[BuildingId::Way(1).object()],
        &read.sites,
        &all_models,
    );
    assert_eq!(found.by_id.get(&BuildingId::Way(1)), Some(&UserSite::Gone));
}

#[test]
fn a_wanted_id_that_is_gone_is_a_warning() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    // the building is not in OpenStreetMap any more: the stage warns of the wish, and it is no object of its own
    let gone = BuildingId::Way(404);
    let found = user_sites(&[], &[gone.object()], &read.sites, &all_models);
    assert_eq!(found.by_id.get(&gone), Some(&UserSite::Wanted));
    assert!(!found.by_id.contains_key(&BuildingId::Way(1)));
    assert_eq!((found.orphans, found.missing), (Vec::new(), Vec::new()));
    assert_eq!(found.applied, Vec::new());
}

#[test]
fn a_model_that_is_gone_is_reported_and_chosen_anew() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let building = BuildingId::Way(1);
    let missing_model = |model: &str| model != "dz/gone.p3d";
    // a replacement whose model is in no archive is no building to put: the stage reports it and chooses the
    // building anew, as if the user had not replaced it
    let found = user_sites(
        &[replaced(building, "dz/gone.p3d")],
        &[],
        &read.sites,
        &missing_model,
    );
    assert!(!found.by_id.contains_key(&building));
    assert_eq!(
        found.missing,
        [(building, "dz/gone.p3d".to_string())],
        "the missing model is reported"
    );
    assert_eq!(found.orphans, Vec::new());
    assert_eq!(found.applied, Vec::new());

    // a move whose model is gone the same way
    let found = user_sites(
        &[moved(building, "dz/gone.p3d", (5.0, 5.0), 0.0)],
        &[],
        &read.sites,
        &missing_model,
    );
    assert!(!found.by_id.contains_key(&building));
    assert_eq!(found.missing, [(building, "dz/gone.p3d".to_string())]);
}

#[test]
fn a_moved_building_that_osm_no_longer_has_stands_on_its_own() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    // moved: an object of its own where the user put it, so that the model stands there as a hand-placed one
    let found = user_sites(
        &[moved(
            BuildingId::Way(99),
            "dz/house.p3d",
            (12.0, -7.0),
            0.0,
        )],
        &[],
        &read.sites,
        &all_models,
    );
    assert_eq!(found.by_id, BTreeMap::new(), "no building was taken");
    assert_eq!(
        found.orphans,
        [OrphanedEdit {
            id: BuildingId::Way(99).object(),
            at: (12.0, -7.0),
        }]
    );
    assert_eq!(found.applied, Vec::new());
    // replaced: its object stands where the pin has it
    let found = user_sites(
        &[replaced(BuildingId::Way(99), "dz/new.p3d")],
        &[],
        &read.sites,
        &all_models,
    );
    assert_eq!(
        found.orphans,
        [OrphanedEdit {
            id: BuildingId::Way(99).object(),
            at: (0.0, 0.0),
        }]
    );
}

#[test]
fn edits_of_a_part_are_told() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let building = BuildingId::Way(1);
    // the second part of a palace: the whole building it belongs to exists, but the edit is not one of the building
    let mut part = moved(building, "dz/house.p3d", (5.0, 5.0), 0.0);
    part.id = building.part(2);
    let found = user_sites(&[part], &[], &read.sites, &all_models);
    assert_eq!(found.unknown, [building.part(2)]);
    assert_eq!(found.by_id, BTreeMap::new(), "no building was taken");
    assert_eq!(found.applied, Vec::new());
    // an edit of the whole building is not told and is no object either
    let found = user_sites(
        &[moved(building, "dz/house.p3d", (5.0, 5.0), 0.0)],
        &[],
        &read.sites,
        &all_models,
    );
    assert_eq!(found.unknown, Vec::new());
    assert!(found.by_id.contains_key(&building));
}

#[test]
fn an_orphan_with_a_gone_model_is_no_object() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    let read = map.read();
    let gone = BuildingId::Way(404);
    // a moved building OpenStreetMap no longer has stands where the user put it, as an object of its own
    let found = user_sites(
        &[moved(gone, "dz/house.p3d", (30.0, -40.0), 90.0)],
        &[],
        &read.sites,
        &all_models,
    );
    assert_eq!(found.orphans.len(), 1);
    let object = found.orphan_objects.first().expect("an object");
    assert_eq!(object.id, None, "it belongs to no generated object");
    assert_eq!(object.model, "dz/house.p3d");
    assert_eq!((object.x, object.y), (30.0, -40.0));
    assert_eq!(object.yaw.to_bits(), 90.0_f64.to_bits());
    assert_eq!(object.scale.to_bits(), 1.0_f64.to_bits());
    // a replaced one stands where the build had the building
    let found = user_sites(
        &[replaced(gone, "dz/new.p3d")],
        &[],
        &read.sites,
        &all_models,
    );
    let object = found.orphan_objects.first().expect("an object");
    assert_eq!(object.model, "dz/new.p3d");
    assert_eq!((object.x, object.y), (0.0, 0.0));
    // a model in no archive is told for the finding and is no object at all
    let found = user_sites(
        &[replaced(gone, "dz/gone.p3d")],
        &[],
        &read.sites,
        &|model: &str| model != "dz/gone.p3d",
    );
    assert_eq!(found.orphans.len(), 1, "the edit is still an orphan");
    assert_eq!(found.orphan_objects, Vec::new());
    assert_eq!(found.missing, [(gone, "dz/gone.p3d".to_string())]);
}

// The side of a street a building belongs to (design 6.3, rule 4).
//
// Positions are map metres east and north of the middle of the map; a distance from a wall to a road is a real one,
// and a place along a street is a map one.

/// A street of a village or a town.
const STREET: &[(&str, &str)] = &[("highway", "residential")];
/// A narrower street.
const NARROW: &[(&str, &str)] = &[("highway", "tertiary")];
/// A driveway: painted, and no stretch of the road graph.
const DRIVEWAY: &[(&str, &str)] = &[("highway", "service"), ("service", "driveway")];

/// A way as [`classify`] makes it from these tags.
fn feature(n: i64, tags: &[(&str, &str)], nodes: &[i64], points: &[Point]) -> Feature {
    Feature {
        id: format!("osm/way/{n}/0"),
        way_id: n,
        source: Source::Osm,
        kind: classify(&tags_of(tags)).expect("a way of the map"),
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

/// Two streets crossing at the middle of the map, drawn west to east and south to north.
fn crossed_streets() -> Vec<Feature> {
    vec![
        feature(
            1,
            STREET,
            &[1, 2, 3],
            &[(-200.0, 0.0), (0.0, 0.0), (200.0, 0.0)],
        ),
        feature(
            2,
            STREET,
            &[4, 2, 5],
            &[(0.0, -200.0), (0.0, 0.0), (0.0, 200.0)],
        ),
    ]
}

/// The id of the stretch that way `n` is made of.
fn stretch_of(graph: &RoadGraph, n: i64) -> String {
    graph
        .stretches
        .iter()
        .find(|s| s.made_of().contains(&n))
        .expect("a stretch of the way")
        .id
        .clone()
}

/// The lowest way id of the ways the stretch `id` is made of.
fn way_of(graph: &RoadGraph, id: &str) -> i64 {
    graph
        .stretches
        .iter()
        .find(|s| s.id == id)
        .expect("a stretch")
        .made_of()
        .into_iter()
        .min()
        .expect("a way")
}

/// The place `along` metres from the start of the stretch `id`.
fn at(graph: &RoadGraph, id: &str, along: f64) -> Point {
    let s = graph
        .stretches
        .iter()
        .find(|s| s.id == id)
        .expect("a stretch");
    let mut run = 0.0;
    for pair in s.points.windows(2) {
        let &[a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if along <= run + length {
            let t = if length > 0.0 {
                ((along - run) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
        }
        run += length;
    }
    s.points.last().copied().expect("a stretch has points")
}

/// Whether two lengths agree to the centimetre.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.01
}

/// A group of buildings of one place.
fn group(kind: GroupKind, members: impl IntoIterator<Item = usize>) -> Group {
    Group {
        kind,
        members: members.into_iter().collect(),
    }
}

/// The sides of a village of these houses, by id, whatever order they came in.
fn sides_of(sites: &[Site], ways: &[Feature], scale: &Scale) -> Vec<(BuildingId, Option<Foot>)> {
    let found = groups(sites, scale);
    let assigned = roles(sites, &found, scale);
    let graph = build_graph(ways);
    let mut out: Vec<(BuildingId, Option<Foot>)> = feet(sites, &found, &assigned, &graph, scale)
        .into_iter()
        .enumerate()
        .filter_map(|(i, foot)| Some((sites.get(i)?.id, foot)))
        .collect();
    out.sort_by_key(|(id, _)| *id);
    out
}

#[test]
fn a_corner_house_belongs_to_the_nearer_road() {
    let ways = crossed_streets();
    let graph = build_graph(&ways);
    // 10 x 10 m, its walls 14 m from the east-west street and 15 m from the north-south one
    let sites = [site(1, (20.0, 19.0), 10.0, 10.0, HOUSE)];
    let found = [group(GroupKind::Village, [0])];
    let assigned = vec![Role::Main];
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    let foot = beside[0].clone().expect("a side of the nearer street");
    assert_eq!(way_of(&graph, &foot.side.stretch), 1, "the nearer road");
    // wall to edge: 14 m to the middle of the 10 m street, less its half
    assert!(near(foot.away_m, 9.0), "{}", foot.away_m);
    let (x, y) = at(&graph, &foot.side.stretch, foot.along_m);
    assert!(near(x, 20.0) && near(y, 0.0), "the foot at ({x}, {y})");
    assert!(foot.side.left, "north of a street drawn west to east");
}

#[test]
fn a_tie_goes_to_the_bigger_road() {
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    let sites = [site(1, (0.0, 0.0), 10.0, 10.0, HOUSE)];
    let found = [group(GroupKind::Village, [0])];
    let assigned = vec![Role::Main];
    // a 10 m street 30 m north and a 7 m one 28.5 m south: both edges 20 m from a wall
    let ways = [
        feature(1, STREET, &[1, 2], &[(-200.0, 30.0), (200.0, 30.0)]),
        feature(2, NARROW, &[3, 4], &[(-200.0, -28.5), (200.0, -28.5)]),
    ];
    let graph = build_graph(&ways);
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    let foot = beside[0].clone().expect("a side");
    assert!(near(foot.away_m, 20.0), "{}", foot.away_m);
    assert!(!foot.side.left, "south of the bigger street");
    assert_eq!(foot.side.stretch, stretch_of(&graph, 1), "the bigger road");
    // of two roads of one size the lower way id wins, whatever the order of the ways
    let ways = [
        feature(4, NARROW, &[3, 4], &[(-200.0, -28.5), (200.0, -28.5)]),
        feature(3, NARROW, &[1, 2], &[(-200.0, 28.5), (200.0, 28.5)]),
    ];
    let graph = build_graph(&ways);
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    let foot = beside[0].clone().expect("a side");
    assert_eq!(foot.side.stretch, stretch_of(&graph, 3), "the lower way id");
}

#[test]
fn left_and_right_of_a_street() {
    let ways = [feature(1, STREET, &[1, 2], &[(-200.0, 0.0), (200.0, 0.0)])];
    let graph = build_graph(&ways);
    let sites = [
        site(1, (0.0, 20.0), 10.0, 10.0, HOUSE),
        site(2, (0.0, -20.0), 10.0, 10.0, HOUSE),
    ];
    let found = [group(GroupKind::Village, [0, 1])];
    let assigned = vec![Role::Main; 2];
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    let north = beside[0].clone().expect("a side");
    let south = beside[1].clone().expect("a side");
    assert_eq!(north.side.stretch, south.side.stretch);
    assert!(north.side.left, "north of a street drawn west to east");
    assert!(!south.side.left, "south of the same street");
    // the graph draws a stretch from its lower node id, so a street drawn the other way has the same two sides
    let ways = [feature(1, STREET, &[2, 1], &[(200.0, 0.0), (-200.0, 0.0)])];
    let graph = build_graph(&ways);
    assert_eq!(feet(&sites, &found, &assigned, &graph, &scale), beside);
}

#[test]
fn the_side_ends_at_41_m_real() {
    // a 10 m street in the middle, and a 10 x 10 m house north of it: 40 m from a wall to the edge of the street is a
    // side, 41 m is the yard. At 1:2 the house stands at half the map metres, so its wall is twice as far in reality.
    for (horizontal, yes, no) in [(1.0, 50.0, 51.0), (0.5, 25.0, 25.5)] {
        let scale = Scale {
            horizontal,
            height: 1.0,
        };
        let ways = [feature(1, STREET, &[1, 2], &[(-200.0, 0.0), (200.0, 0.0)])];
        let graph = build_graph(&ways);
        let found = [group(GroupKind::Village, [0])];
        let assigned = vec![Role::Main];
        let sites = [site(1, (0.0, yes), 10.0, 10.0, HOUSE)];
        let beside = feet(&sites, &found, &assigned, &graph, &scale);
        let foot = beside[0]
            .clone()
            .unwrap_or_else(|| panic!("a side at {yes} m"));
        assert!(near(foot.away_m, 40.0), "{horizontal}: {}", foot.away_m);
        let sites = [site(1, (0.0, no), 10.0, 10.0, HOUSE)];
        let beside = feet(&sites, &found, &assigned, &graph, &scale);
        assert_eq!(beside[0], None, "{horizontal}: 41 m is the yard");
    }
}

#[test]
fn a_house_on_a_driveway_belongs_to_the_street() {
    let ways = [
        feature(1, STREET, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)]),
        // a driveway from the street up to its house, painted and in no graph
        feature(2, DRIVEWAY, &[3, 4], &[(15.0, 0.0), (15.0, 30.0)]),
    ];
    let graph = build_graph(&ways);
    assert_eq!(graph.stretches.len(), 1, "a driveway is no stretch");
    let sites = [site(1, (25.0, 30.0), 10.0, 10.0, HOUSE)];
    let found = [group(GroupKind::Village, [0])];
    let assigned = vec![Role::Main];
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    let foot = beside[0].clone().expect("a side of the street");
    assert_eq!(foot.side.stretch, stretch_of(&graph, 1));
    // 5 m from the driveway, 20 m from the edge of the street
    assert!(near(foot.away_m, 20.0), "{}", foot.away_m);
}

#[test]
fn farms_and_outbuildings_have_no_side() {
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    // three houses of a farm in a row, a street 20 m south of them
    let sites = [
        site(1, (0.0, 0.0), 10.0, 10.0, HOUSE),
        site(2, (30.0, 0.0), 10.0, 10.0, HOUSE),
        site(3, (60.0, 0.0), 10.0, 10.0, HOUSE),
    ];
    let ways = [feature(
        1,
        STREET,
        &[1, 2],
        &[(-100.0, -20.0), (200.0, -20.0)],
    )];
    let graph = build_graph(&ways);
    let found = groups(&sites, &scale);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, GroupKind::Farm);
    let assigned = roles(&sites, &found, &scale);
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    assert_eq!(beside, [None, None, None], "a farm has no street sides");
    // a village: its main buildings and a church get a side, a shed beside one does not
    let mut sites: Vec<Site> = (0..9)
        .map(|i| {
            let east = 30.0 * f64::from(u32::try_from(i).unwrap());
            site(i64::from(i) + 1, (east, 0.0), 10.0, 10.0, HOUSE)
        })
        .collect();
    sites.push(site(20, (8.0, 12.0), 4.0, 4.0, &[("building", "shed")]));
    sites.push(site(
        21,
        (120.0, 0.0),
        20.0,
        12.0,
        &[("building", "church")],
    ));
    let ways = [feature(
        1,
        STREET,
        &[1, 2],
        &[(-100.0, -20.0), (300.0, -20.0)],
    )];
    let graph = build_graph(&ways);
    let found = groups(&sites, &scale);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, GroupKind::Village);
    let assigned = roles(&sites, &found, &scale);
    assert_eq!(assigned[9], Role::Outbuilding);
    assert_eq!(assigned[10], Role::Landmark);
    let beside = feet(&sites, &found, &assigned, &graph, &scale);
    assert_eq!(beside[9], None, "a shed has no side");
    assert!(beside[10].is_some(), "a landmark has one");
    for (i, foot) in beside.iter().take(9).enumerate() {
        assert!(foot.is_some(), "main building {i} has a side");
    }
}

#[test]
fn the_sides_do_not_depend_on_the_input_order() {
    let ways = crossed_streets();
    let mut sites: Vec<Site> = Vec::new();
    for i in 0..11_i64 {
        let east = 25.0 * f64::from(u32::try_from(i).unwrap()) - 100.0;
        sites.push(site(i + 1, (east, 18.0), 10.0, 10.0, HOUSE));
    }
    sites.push(site(
        20,
        (60.0, -12.0),
        12.0,
        9.0,
        &[("building", "school")],
    ));
    sites.push(site(21, (-30.0, -14.0), 8.0, 8.0, HOUSE));
    let scale = Scale {
        horizontal: 1.0,
        height: 1.0,
    };
    let forward = sides_of(&sites, &ways, &scale);
    let mut backward: Vec<Site> = sites.iter().rev().cloned().collect();
    let turned: Vec<Feature> = ways.iter().rev().cloned().collect();
    let back = sides_of(&backward, &turned, &scale);
    assert_eq!(forward, back);
    // and the same with another scale, where the rects stay as large as they are in reality
    backward.reverse();
    let scale = Scale {
        horizontal: 0.5,
        height: 1.0,
    };
    assert_eq!(
        sides_of(&sites, &ways, &scale),
        sides_of(&backward, &ways, &scale)
    );
}

// --- who stays in a village or a town (design 6.3 rule 4 and 6.4) ---------------------------------------------------

/// The real size of the house every test of this section builds with.
const HOUSE_W: f64 = 10.0;
const HOUSE_D: f64 = 8.0;

/// A model whose rectangle is around its zero, its long side east, so that the outline of a building is its own.
fn a_model(path: &str, category: Category, width: f64, depth: f64) -> BuildingModel {
    let mut one = model(path, category, width, depth);
    one.shape.rect.centre = (0.0, 0.0);
    one.shape.rect.along = (1.0, 0.0);
    one
}

/// A project with the buildings, the roads and the models of a village or a town, as [`plan`] reads them.
#[derive(Clone)]
struct Town {
    read: ReadSites,
    features: Vec<Feature>,
    ways: Vec<OsmWay>,
    models: Vec<BuildingModel>,
    user: UserSites,
    settings: BuildingSettings,
    scale: Scale,
    classes: BTreeMap<i64, StreetClass>,
    graph: RoadGraph,
}

impl Town {
    /// A town of houses of [`HOUSE_W`] by [`HOUSE_D`] metres at 1:1, of the given density.
    fn new(density: f64) -> Town {
        Town {
            read: ReadSites {
                sites: Vec::new(),
                skipped: SkippedSites::default(),
            },
            features: Vec::new(),
            ways: Vec::new(),
            models: vec![
                a_model("house.p3d", Category::House, HOUSE_W, HOUSE_D),
                a_model("church.p3d", Category::Church, 20.0, 12.0),
            ],
            user: UserSites::default(),
            settings: BuildingSettings {
                enabled: true,
                density,
                seed: 7,
            },
            scale: Scale {
                horizontal: 1.0,
                height: 1.0,
            },
            classes: BTreeMap::new(),
            graph: build_graph(&[]),
        }
    }

    /// The classes of the ways and their graph, as the plan reads them.
    fn roads(&mut self) {
        self.classes = street_classes(&OsmWays {
            ways: self.ways.clone(),
            skipped: 0,
        });
        self.graph = build_graph(&self.features);
    }

    /// The building of `n` with its own tags, a real [`HOUSE_W`] by [`HOUSE_D`] metres large.
    fn tagged(&mut self, n: i64, at: Point, tags: &[(&str, &str)]) -> &mut Town {
        let mut one = site(n, at, HOUSE_W, HOUSE_D, tags);
        one.long_m = HOUSE_W;
        one.area_m2 = HOUSE_W * HOUSE_D;
        self.read.sites.push(one);
        self
    }

    /// The house of `n` at `at`, without a deciding tag.
    fn house(&mut self, n: i64, at: Point) -> &mut Town {
        self.tagged(n, at, HOUSE)
    }

    /// `count` houses from `first` on, `step` map metres apart, east of `at`.
    fn row(&mut self, first: i64, at: Point, count: i64, step: f64) -> &mut Town {
        for k in 0..count {
            #[expect(clippy::cast_precision_loss, reason = "small whole numbers in a test")]
            let east = at.0 + step * (k as f64);
            self.house(first + k, (east, at.1));
        }
        self
    }

    /// The nodes of way `way` along `points`: one of its own at each point, as the graph reads them.
    fn nodes(way: i64, points: &[Point]) -> Vec<i64> {
        (0..points.len())
            .map(|i| {
                #[expect(clippy::cast_possible_wrap, reason = "a handful of points in a test")]
                let at = i as i64;
                way * 100 + at
            })
            .collect()
    }

    /// A road of way `way` along `points`.
    fn road(&mut self, way: i64, highway: &str, points: &[Point]) -> &mut Town {
        let nodes = Town::nodes(way, points);
        self.street(way, highway, &nodes, points)
    }

    /// A road of way `way` along `points`, with the nodes the graph joins it by.
    fn street(&mut self, way: i64, highway: &str, nodes: &[i64], points: &[Point]) -> &mut Town {
        let tags = [("highway", highway)];
        self.features.push(feature(way, &tags, nodes, points));
        self.ways.push(OsmWay {
            id: way,
            tags: tags_of(&tags),
            nodes: nodes.to_vec(),
            points: points.to_vec(),
        });
        self.roads();
        self
    }

    /// A village in a grid of streets: the vertical ones at `xs` from the first of `ys` to the second, joined by a
    /// horizontal one at each of `ys`, with `per_block` houses in every block between two of them. A block narrower
    /// than 16 m is too narrow for houses (design 6.6, rule 5).
    fn grid(&mut self, xs: &[f64], ys: [f64; 2], per_block: usize) -> &mut Town {
        let node = |at: usize, high: bool| {
            let at = i64::try_from(10 * at + usize::from(high)).unwrap_or(0);
            1000 + at
        };
        for (at, &x) in xs.iter().enumerate() {
            let way = 11 + i64::try_from(at).unwrap_or(0);
            self.street(
                way,
                "residential",
                &[node(at, false), node(at, true)],
                &[(x, ys[0]), (x, ys[1])],
            );
        }
        for (n, &y) in ys.iter().enumerate() {
            let way = 21 + i64::try_from(n).unwrap_or(0);
            let nodes: Vec<i64> = (0..xs.len()).map(|at| node(at, n == 1)).collect();
            let points: Vec<Point> = xs.iter().map(|&x| (x, y)).collect();
            self.street(way, "residential", &nodes, &points);
        }
        let step = (ys[1] - ys[0]) / {
            #[expect(clippy::cast_precision_loss, reason = "a handful of houses in a test")]
            let count = (per_block + 1) as f64;
            count
        };
        for (block, pair) in xs.windows(2).enumerate() {
            let (Some(&from), Some(&to)) = (pair.first(), pair.last()) else {
                continue;
            };
            let middle = f64::midpoint(from, to);
            for k in 0..per_block {
                #[expect(clippy::cast_precision_loss, reason = "a handful of houses in a test")]
                let at_k = (k + 1) as f64;
                #[expect(clippy::cast_possible_wrap, reason = "a handful of houses in a test")]
                let id = 500 + 100 * (block as i64) + (k as i64);
                self.house(id, (middle, ys[0] + step * at_k));
            }
        }
        self
    }

    /// A driveway of way `way` along `points`: painted, and in no road graph.
    fn driveway(&mut self, way: i64, points: &[Point]) -> &mut Town {
        let tags = [("highway", "service"), ("service", "driveway")];
        let nodes = Town::nodes(way, points);
        self.features.push(feature(way, &tags, &nodes, points));
        self.ways.push(OsmWay {
            id: way,
            tags: tags_of(&tags),
            nodes,
            points: points.to_vec(),
        });
        self.roads();
        self
    }

    /// The plan of the map.
    fn plan(&self) -> BuildingPlan<'_> {
        plan(&PlanInput {
            climate: Climate::Temperate,
            terrain: None,
            sites: &self.read,
            graph: &self.graph,
            classes: &self.classes,
            features: &self.features,
            lots: &[],
            models: &self.models,
            user: &self.user,
            settings: &self.settings,
            scale: &self.scale,
            cell_m: 4.0,
        })
    }

    /// The buildings of the plan that are chosen, by id.
    fn chosen(&self, plan: &BuildingPlan<'_>) -> Vec<BuildingId> {
        let mut found: Vec<BuildingId> = (0..self.read.sites.len())
            .filter(|&i| plan.chosen.get(i).is_some_and(Option::is_some))
            .filter_map(|i| self.read.sites.get(i).map(|site| site.id))
            .collect();
        found.sort();
        found
    }

    /// Why the plan left `id` out.
    fn why(&self, plan: &BuildingPlan<'_>, id: BuildingId) -> Option<DropReason> {
        plan.dropped
            .iter()
            .find(|(dropped, _)| *dropped == id)
            .map(|(_, why)| *why)
    }

    /// The ground of the built-up area of the group `number` of the plan, in square metres of the map, and its budget.
    fn ground_and_budget(&self, plan: &BuildingPlan<'_>, number: usize) -> (f64, f64) {
        let group = plan.groups.get(number).expect("a group");
        let ground = built_up_m2(&self.read.sites, &group.members, &|_| false);
        (ground, self.settings.density * ground)
    }

    /// What the chosen ones of the group `number` cover, in square metres of the map: the outlines of their models.
    fn covered(&self, plan: &BuildingPlan<'_>, number: usize) -> f64 {
        let group = plan.groups.get(number).expect("a group");
        group
            .members
            .iter()
            .filter_map(|&i| plan.chosen.get(i)?.as_ref())
            .map(|chosen| match chosen.built.as_ref() {
                Some(Built::Model(model)) => {
                    4.0 * model.shape.rect.half.0 * model.shape.rect.half.1
                }
                Some(Built::Palace(parts)) => {
                    whole(parts).map_or(0.0, |rect| 4.0 * rect.half.0 * rect.half.1)
                }
                None => 0.0,
            })
            .sum()
    }

    /// The number of the group of `kind` of the plan.
    fn group_of(&self, plan: &BuildingPlan<'_>, kind: GroupKind) -> usize {
        plan.groups
            .iter()
            .position(|group| group.kind == kind)
            .expect("a group of this kind")
    }

    /// The stretches of the map that way `way` is made of, by id: the roads as `plan` reads them.
    fn stretches_of(&self, way: i64) -> Vec<String> {
        self.graph
            .stretches
            .iter()
            .filter(|stretch| stretch.made_of().contains(&way))
            .map(|stretch| stretch.id.clone())
            .collect()
    }
}

/// Whether the plan takes the stretch `id` away (design 6.6).
fn gone(plan: &BuildingPlan<'_>, id: &str) -> bool {
    plan.changes
        .stretches
        .get(id)
        .is_some_and(|change| matches!(change.extent, Some((_, Extent::Remove))))
}

/// A town of four streets with 20 houses on each side and a church: one group, more than 60 buildings.
fn grid_town(density: f64, horizontal: f64) -> Town {
    let mut town = Town::new(density);
    town.scale.horizontal = horizontal;
    for way in 1..=4_i64 {
        #[expect(clippy::cast_precision_loss, reason = "small whole numbers in a test")]
        let y = 40.0 * ((way - 1) as f64);
        town.road(way, "residential", &[(-160.0, y), (160.0, y)]);
        for (first, at) in [(0_i64, y + 10.0), (100, y - 10.0)] {
            town.row(way * 1000 + first, (-152.0, at), 20, 16.0);
        }
    }
    // the road the four of them join
    let nodes: Vec<i64> = (1..=4)
        .flat_map(|way| Town::nodes(way, &[(0.0, 0.0)]))
        .collect();
    let ends = [
        (-160.0, 0.0),
        (-160.0, 40.0),
        (-160.0, 80.0),
        (-160.0, 120.0),
    ];
    town.street(5, "tertiary", &nodes, &ends);
    town.tagged(900, (0.0, -20.0), &[("building", "church")]);
    town
}

/// The fronts of the chosen main buildings and landmarks of every side of the plan plus the gaps between them, against
/// the length of its street (design 6.4, rules 5 and 8).
fn sides_hold(plan: &BuildingPlan<'_>) {
    let mut per_side: BTreeMap<(String, bool), Vec<f64>> = BTreeMap::new();
    for (i, foot) in plan.feet.iter().enumerate() {
        let (Some(foot), Some(Some(chosen))) = (foot, plan.chosen.get(i)) else {
            continue;
        };
        if chosen.role == Role::Outbuilding {
            continue;
        }
        let front = match chosen.built.as_ref() {
            Some(Built::Model(model)) => 2.0 * model.shape.rect.half.0.max(model.shape.rect.half.1),
            Some(Built::Palace(parts)) => {
                whole(parts).map_or(0.0, |rect| 2.0 * rect.half.0.max(rect.half.1))
            }
            None => continue,
        };
        per_side
            .entry((foot.side.stretch.clone(), foot.side.left))
            .or_default()
            .push(front);
    }
    for ((stretch, left), fronts) in per_side {
        let len = plan
            .side_len_m
            .get(&SideId {
                stretch: stretch.clone(),
                left,
            })
            .copied()
            .expect("a side of the plan");
        #[expect(clippy::cast_precision_loss, reason = "a handful of houses in a test")]
        let gaps = GAP_M * ((fronts.len() - 1) as f64);
        let total: f64 = fronts.iter().sum::<f64>() + gaps;
        assert!(
            total <= len + 1e-6,
            "the side {stretch} holds {total} m of {len} m"
        );
    }
}

#[test]
fn a_town_keeps_to_its_density() {
    // 0.155 is the density of the official maps: about a sixth of the built-up ground stays (design 6.4)
    for horizontal in [1.0, 0.5] {
        let town = grid_town(0.155, horizontal);
        let plan = town.plan();
        let number = town.group_of(&plan, GroupKind::Town);
        let (ground, budget) = town.ground_and_budget(&plan, number);
        assert!(ground > 5_000.0, "the ground of the town: {ground}");
        let covered = town.covered(&plan, number);
        let share = covered / ground;
        // at 1:2 two of the four streets stay, and their sides are full before the last houses of the budget
        let least = if horizontal < 1.0 { 0.13 } else { 0.14 };
        assert!(
            (least..=0.17).contains(&share),
            "at 1:{} the chosen cover {share} of {ground} m², budget {budget}, covered {covered}",
            1.0 / horizontal
        );
        assert!(
            covered <= budget + 1e-6,
            "over the budget: {covered} of {budget}"
        );
        sides_hold(&plan);
        // the church is a landmark: it stays, whatever the density
        let church = BuildingId::Way(900);
        assert!(town.chosen(&plan).contains(&church), "the church went");
    }
    // a higher density keeps more
    let low = grid_town(0.155, 1.0);
    let low_plan = low.plan();
    let high = grid_town(0.4, 1.0);
    let high_plan = high.plan();
    let low_number = low.group_of(&low_plan, GroupKind::Town);
    let high_number = high.group_of(&high_plan, GroupKind::Town);
    let low_share =
        low.covered(&low_plan, low_number) / low.ground_and_budget(&low_plan, low_number).0;
    let high_share =
        high.covered(&high_plan, high_number) / high.ground_and_budget(&high_plan, high_number).0;
    assert!(
        high_share > low_share + 0.05,
        "0.4 covers {high_share}, 0.155 covers {low_share}"
    );
    // a town of 8 x 320 m of side holds no more than the fronts of what stands in it, so 0.4 fills the sides and stops
    // there rather than at its budget
    assert!(high.chosen(&high_plan).len() > low.chosen(&low_plan).len());
    // nothing goes for a density of 0 but what the rules keep anyway: the landmarks, the ones the user wants back and
    // the ones that stand alone, as rule 2 thins only what is crowded
    let mut none = grid_town(0.0, 1.0);
    none.user
        .by_id
        .insert(BuildingId::Way(1010), UserSite::Wanted);
    // two houses 45 m from the row and 40 m from each other: crowded with nothing
    none.house(950, (100.0, 180.0));
    none.house(951, (140.0, 180.0));
    let plan = none.plan();
    assert_eq!(
        none.why(&plan, BuildingId::Way(900)),
        None,
        "a density of 0 drops its landmark"
    );
    assert_eq!(
        none.why(&plan, BuildingId::Way(1010)),
        None,
        "a density of 0 drops the house the user wants back"
    );
    for alone in [950_i64, 951] {
        assert_eq!(
            none.why(&plan, BuildingId::Way(alone)),
            None,
            "a density of 0 drops the house that stands alone"
        );
    }
    let chosen = none.chosen(&plan);
    assert!(
        chosen.len() < 161,
        "a density of 0 kept all {} houses",
        chosen.len()
    );
    // the rest is dropped for the density, and not for anything else
    for id in [11_i64, 12, 21, 22, 900, 950, 951, 1010] {
        let why = none.why(&plan, BuildingId::Way(id));
        assert!(
            why.is_none() || why == Some(DropReason::Density),
            "{id} went for {why:?}"
        );
    }
}

#[test]
fn a_village_under_its_budget_loses_nothing() {
    let mut town = Town::new(0.5);
    town.road(1, "residential", &[(-100.0, 0.0), (100.0, 0.0)]);
    town.row(10, (-72.0, 10.0), 10, 16.0);
    let plan = town.plan();
    assert_eq!(plan.groups.len(), 1, "one group");
    assert_eq!(plan.groups[0].kind, GroupKind::Village);
    let (ground, budget) = town.ground_and_budget(&plan, 0);
    let all = 10.0 * HOUSE_W * HOUSE_D;
    assert!(
        budget > all,
        "the budget of {ground} m² is {budget}, all of them {all}"
    );
    assert_eq!(
        town.chosen(&plan).len(),
        10,
        "a village under its budget loses nothing"
    );
    assert_eq!(plan.dropped, Vec::new());
}

#[test]
fn a_narrow_block_goes_before_the_choice() {
    // three streets at 0, 14 and 42 m: the block between the first two is too narrow for houses (design 6.6, rule 5)
    let mut town = Town::new(0.9);
    town.grid(&[0.0, 14.0, 42.0], [0.0, 80.0], 5);
    let plan = town.plan();
    let gone_street = town.stretches_of(12);
    assert!(!gone_street.is_empty(), "the street at 14 m is no stretch");
    for id in &gone_street {
        assert!(gone(&plan, id), "the narrow block kept its street {id}");
    }
    for way in [11_i64, 13] {
        for id in town.stretches_of(way) {
            assert!(!gone(&plan, &id), "the street that stays went: {id}");
        }
    }
    // the houses of the street that went belong to the other ones, and none has a foot on a stretch that went
    let mut beside = 0;
    for (i, foot) in plan.feet.iter().enumerate() {
        let Some(foot) = foot else { continue };
        assert!(
            !gone_street.contains(&foot.side.stretch),
            "house {i} has a foot on the street that went"
        );
        beside += 1;
    }
    assert_eq!(beside, 10, "every house belongs to a street that stays");
    assert_eq!(town.chosen(&plan).len(), 10, "the village lost a house");
}

#[test]
fn a_service_road_of_dropped_houses_goes() {
    // a town whose houses stand at one street, and a service road that leads to three houses that are no candidates:
    // they have no model at all (design 6.6, rule 3)
    let mut town = Town::new(0.155);
    town.road(1, "residential", &[(-160.0, 0.0), (160.0, 0.0)]);
    town.row(10, (-152.0, 10.0), 20, 16.0);
    town.road(2, "service", &[(0.0, 20.0), (0.0, 200.0)]);
    for k in 0..3_u32 {
        town.tagged(
            100 + i64::from(k),
            (0.0, 60.0 + 20.0 * f64::from(k)),
            &[("building", "ruins")],
        );
    }
    let plan = town.plan();
    assert_eq!(
        town.why(&plan, BuildingId::Way(100)),
        Some(DropReason::NoModel),
        "the ruin is no building of ours"
    );
    for id in town.stretches_of(2) {
        assert!(
            gone(&plan, &id),
            "the service road of the ruins stays: {id}"
        );
    }
    // the same road with a house that stands at it stays
    let mut town = Town::new(0.155);
    town.road(1, "residential", &[(-160.0, 0.0), (160.0, 0.0)]);
    town.row(10, (-152.0, 10.0), 20, 16.0);
    town.road(2, "service", &[(0.0, 20.0), (0.0, 200.0)]);
    town.house(100, (0.0, 60.0));
    let plan = town.plan();
    assert_eq!(
        town.why(&plan, BuildingId::Way(100)),
        None,
        "the house went"
    );
    for id in town.stretches_of(2) {
        assert!(
            !gone(&plan, &id),
            "the road of the house that stands went: {id}"
        );
    }
}

#[test]
fn a_driveway_of_a_dropped_house_goes() {
    // a town with a driveway to a house that stands and one to a house that has no model (design 6.6, rule 4)
    let mut town = Town::new(0.155);
    town.road(1, "residential", &[(-160.0, 0.0), (160.0, 0.0)]);
    town.row(10, (-152.0, 10.0), 20, 16.0);
    town.driveway(2, &[(0.0, 30.0), (0.0, 60.0)]);
    town.house(100, (0.0, 70.0));
    town.driveway(3, &[(48.0, 30.0), (48.0, 60.0)]);
    town.tagged(101, (48.0, 70.0), &[("building", "ruins")]);
    let plan = town.plan();
    let driveways = &plan.changes.driveways;
    let stands = driveways.get("osm/way/2/0");
    assert!(
        !matches!(stands, Some(Extent::Remove)),
        "the driveway of the house that stands goes: {driveways:?}"
    );
    let goes = driveways.get("osm/way/3/0");
    assert!(
        matches!(goes, Some(Extent::Remove)),
        "the driveway of the ruin stays: {driveways:?}"
    );
}

#[test]
fn settle_gives_back_what_a_changed_side_frees() {
    // choose thins every side to its part of 80 % of the rest; once the roads are changed, settle hands the rest of the
    // budget out again, up to the lengths of the sides as they then are (design 6.4, rule 8)
    let town = grid_town(0.155, 1.0);
    let plan = town.plan();
    let number = town.group_of(&plan, GroupKind::Town);
    let (_, budget) = town.ground_and_budget(&plan, number);
    let covered = town.covered(&plan, number);
    assert!(
        covered > 0.9 * budget,
        "the plan left {covered} of its {budget} m² of budget to nobody"
    );
    assert!(covered <= budget + 1e-6, "{covered} of {budget}");
    sides_hold(&plan);
}

#[test]
fn a_wanted_house_comes_back() {
    let town = grid_town(0.155, 1.0);
    let plan = town.plan();
    let lost = plan
        .dropped
        .iter()
        .find(|(_, why)| *why == DropReason::Density)
        .map(|(id, _)| *id)
        .expect("a house the density leaves out");
    let mut town = town;
    town.user.by_id.insert(lost, UserSite::Wanted);
    let plan = town.plan();
    let chosen = plan
        .chosen
        .iter()
        .enumerate()
        .find(|(i, _)| town.read.sites.get(*i).map(|site| site.id) == Some(lost))
        .and_then(|(_, chosen)| chosen.clone())
        .unwrap_or_else(|| panic!("the house the user wants back is not chosen"));
    assert_eq!(chosen.role, Role::Landmark, "a wish counts like a landmark");
}

#[test]
fn a_deleted_house_leaves_its_budget_to_the_others() {
    let mut town = grid_town(0.155, 1.0);
    let plan = town.plan();
    let dropped: Vec<BuildingId> = plan
        .dropped
        .iter()
        .filter(|(_, why)| *why == DropReason::Density)
        .map(|(id, _)| *id)
        .collect();
    assert!(dropped.len() > 2, "{dropped:?}");
    let before = town.chosen(&plan);
    let victim = before[0];
    town.user.by_id.insert(victim, UserSite::Gone);
    let plan = town.plan();
    assert_eq!(
        town.why(&plan, victim),
        Some(DropReason::UserDeleted),
        "the house the user took away stands"
    );
    let after: Vec<BuildingId> = plan
        .dropped
        .iter()
        .filter(|(_, why)| *why == DropReason::Density)
        .map(|(id, _)| *id)
        .collect();
    let back: Vec<&BuildingId> = dropped.iter().filter(|id| !after.contains(id)).collect();
    assert!(
        !back.is_empty(),
        "the ground of the house that went came back to nobody"
    );
}

#[test]
fn a_put_house_counts_against_the_budget() {
    let town = grid_town(0.155, 1.0);
    let plan = town.plan();
    let before = town.chosen(&plan);
    let out = plan
        .dropped
        .iter()
        .find(|(_, why)| *why == DropReason::Density)
        .map(|(id, _)| *id)
        .expect("a house the density leaves out");
    let mut town = town;
    // the user puts it west of the town, where nothing stands
    town.user.by_id.insert(
        out,
        UserSite::Put {
            at: (-300.0, 200.0),
            yaw: 0.0,
            model: "house.p3d".to_string(),
        },
    );
    let plan = town.plan();
    assert_eq!(
        town.why(&plan, out),
        None,
        "the house the user put is not chosen"
    );
    let after = town.chosen(&plan);
    let lost: Vec<&BuildingId> = before.iter().filter(|id| !after.contains(id)).collect();
    assert!(
        !lost.is_empty(),
        "the house the user put took no place from another"
    );
    let grouped = town.group_of(&plan, GroupKind::Town);
    let (_, budget) = town.ground_and_budget(&plan, grouped);
    assert!(
        town.covered(&plan, grouped) <= budget + 1e-6,
        "over the budget"
    );
}

#[test]
fn variety_never_overfills_a_side_or_the_budget() {
    // two models of a house, the second 10 % longer and deeper, and a street whose side holds two houses of 10 m and
    // nothing more (design 6.5, rule 5)
    let mut town = Town::new(0.9);
    town.models
        .push(a_model("house_big.p3d", Category::House, 10.8, 8.6));
    town.road(1, "residential", &[(-200.0, 40.0), (200.0, 40.0)]);
    // nine buildings make a village, whose houses have sides: three of them the nearest of the two below
    town.row(10, (-8.0, 50.0), 3, 16.0);
    town.row(13, (56.0, 50.0), 4, 16.0);
    town.road(2, "residential", &[(-12.0, 0.0), (12.0, 0.0)]);
    town.house(20, (-5.0, 10.0));
    town.house(21, (5.0, 10.0));
    let plan = town.plan();
    for id in [20_i64, 21] {
        let chosen = plan
            .chosen
            .iter()
            .enumerate()
            .find(|(i, _)| town.read.sites.get(*i).map(|site| site.id) == Some(BuildingId::Way(id)))
            .and_then(|(_, chosen)| chosen.as_ref())
            .unwrap_or_else(|| panic!("the house {id} is not chosen"));
        assert_eq!(
            chosen.built.as_ref().map(paths_of),
            Some(vec!["house.p3d".to_string()]),
            "the house {id} took a model the side of 24 m does not hold"
        );
    }
    sides_hold(&plan);
    // with a side long enough for it, variety does take the other model
    let mut town = Town::new(0.9);
    town.models
        .push(a_model("house_big.p3d", Category::House, 10.8, 8.6));
    town.road(1, "residential", &[(-200.0, 40.0), (200.0, 40.0)]);
    town.row(10, (-8.0, 50.0), 3, 16.0);
    town.row(13, (56.0, 50.0), 4, 16.0);
    town.road(2, "residential", &[(-40.0, 0.0), (40.0, 0.0)]);
    town.house(20, (-5.0, 10.0));
    town.house(21, (5.0, 10.0));
    let plan = town.plan();
    let mut seen: Vec<String> = Vec::new();
    for i in 0..town.read.sites.len() {
        if let Some(Some(chosen)) = plan.chosen.get(i) {
            seen.extend(chosen.built.as_ref().map(paths_of).unwrap_or_default());
        }
    }
    assert!(
        seen.contains(&"house_big.p3d".to_string()),
        "variety never changes a model where the side holds it: {seen:?}"
    );
    let number = town.group_of(&plan, GroupKind::Village);
    let (_, budget) = town.ground_and_budget(&plan, number);
    assert!(town.covered(&plan, number) <= budget + 1e-6);
}

/// The models a building stands as, by path.
fn paths_of(built: &Built<'_>) -> Vec<String> {
    match built {
        Built::Model(model) => vec![model.path.clone()],
        Built::Palace(parts) => parts.iter().map(|part| part.model.path.clone()).collect(),
    }
}

/// What the plan made of every site, by id: whether it is chosen, as what, and its side.
fn by_id(
    town: &Town,
    plan: &BuildingPlan<'_>,
) -> Vec<(BuildingId, Option<Vec<String>>, Option<Foot>)> {
    let mut found: Vec<(BuildingId, Option<Vec<String>>, Option<Foot>)> =
        (0..town.read.sites.len())
            .filter_map(|i| {
                let site = town.read.sites.get(i)?;
                let models = plan
                    .chosen
                    .get(i)
                    .and_then(Option::as_ref)
                    .and_then(|chosen| chosen.built.as_ref())
                    .map(paths_of);
                Some((site.id, models, plan.feet.get(i).cloned().flatten()))
            })
            .collect();
    found.sort_by_key(|(id, _, _)| *id);
    found
}

#[test]
fn a_street_that_changes_moves_no_group_out_of_reach() {
    // a village in the west with a service road of its own, a farm in the middle and another village in the east
    let mut town = Town::new(0.9);
    town.grid(&[-1200.0, -1186.0, -1158.0], [0.0, 80.0], 5);
    town.road(8, "service", &[(-1140.0, 90.0), (-1140.0, 140.0)]);
    town.house(700, (-1140.0, 100.0));
    town.house(701, (-1140.0, 120.0));
    town.road(9, "track", &[(-100.0, 0.0), (-40.0, 0.0)]);
    town.house(800, (-80.0, 10.0));
    town.house(801, (-60.0, 10.0));
    town.house(802, (-70.0, 20.0));
    town.road(10, "residential", &[(900.0, 0.0), (1100.0, 0.0)]);
    town.row(900, (908.0, 10.0), 9, 16.0);
    let before = town.plan();
    // the service road of the two houses that stand stays
    let service = town.stretches_of(8);
    assert!(!service.is_empty(), "the service road is no stretch");
    for id in &service {
        assert!(!gone(&before, id), "the service road went: {id}");
    }
    let far = |id: &BuildingId| {
        let way = match id {
            BuildingId::Way(n) => *n,
            BuildingId::Relation(_) => 0,
        };
        (800..=802).contains(&way) || (900..=908).contains(&way)
    };
    let of_the_far_places =
        |plan: &BuildingPlan<'_>| -> Vec<(BuildingId, Option<Vec<String>>, Option<Foot>)> {
            by_id(&town, plan)
                .into_iter()
                .filter(|(id, _, _)| far(id))
                .collect()
        };
    let first_run = of_the_far_places(&before);
    // the user takes the houses of that service road away: it has nobody left, and goes
    let mut changed = town.clone();
    for n in [700_i64, 701] {
        changed
            .user
            .by_id
            .insert(BuildingId::Way(n), UserSite::Gone);
    }
    let after = changed.plan();
    assert_ne!(
        before.changes.stretches, after.changes.stretches,
        "the change in the west changed no road"
    );
    assert_eq!(
        of_the_far_places(&after),
        first_run,
        "a change in one village moved a farm and a village far away"
    );
}

proptest! {
    /// Whatever town the plan is given, and in whatever order its sites come: the same choice, every site chosen or
    /// dropped once, and no foot on a stretch that went (design 6.3 rule 4 and 6.4).
    #[test]
    fn the_plan_does_not_depend_on_the_order_of_the_sites(
        houses in proptest::collection::vec((0.0..140.0_f64, 0.0..100.0_f64, 0..3_u8), 3..24),
        density in 0.05..0.4_f64,
        order in proptest::collection::vec(0.0..1.0_f64, 24),
    ) {
        let mut town = Town::new(density);
        town.road(1, "residential", &[(-20.0, 0.0), (160.0, 0.0)]);
        town.road(2, "residential", &[(-20.0, 40.0), (160.0, 40.0)]);
        for (n, &(east, north, kind)) in houses.iter().enumerate() {
            #[expect(clippy::cast_possible_wrap, reason = "small whole numbers in a test")]
            let id = n as i64 + 1;
            match kind {
                0 => { town.house(id, (east, north + 10.0)); }
                1 => { town.tagged(id, (east, north + 10.0), &[("building", "church")]); }
                _ => { town.tagged(id, (east, north + 10.0), &[("building", "ruins")]); }
            }
        }
        let plan = town.plan();

        // every site is chosen or dropped, once
        let mut chosen: Vec<BuildingId> = town.chosen(&plan);
        chosen.sort();
        let mut dropped: Vec<BuildingId> = plan.dropped.iter().map(|(id, _)| *id).collect();
        dropped.sort();
        let mut all: Vec<BuildingId> = chosen.clone();
        all.extend(&dropped);
        all.sort();
        let mut ids: Vec<BuildingId> = town.read.sites.iter().map(|site| site.id).collect();
        ids.sort();
        prop_assert_eq!(all, ids.clone());

        // no house has a foot on a stretch that went
        for foot in plan.feet.iter().flatten() {
            prop_assert!(!gone(&plan, &foot.side.stretch), "a foot on a stretch that went");
        }

        // the same town in another order: the same choice, by id
        let mut shuffled = town.read.sites.clone();
        let mut keys: Vec<f64> = order.iter().copied().take(shuffled.len()).collect();
        keys.resize(shuffled.len(), 0.0);
        let mut paired: Vec<(f64, Site)> = keys.into_iter().zip(shuffled.drain(..)).collect();
        paired.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut other = Town::new(density);
        other.models = town.models.clone();
        other.road(1, "residential", &[(-20.0, 0.0), (160.0, 0.0)]);
        other.road(2, "residential", &[(-20.0, 40.0), (160.0, 40.0)]);
        other.read.sites = paired.into_iter().map(|(_, site)| site).collect();
        let again = other.plan();
        prop_assert_eq!(by_id(&other, &again), by_id(&town, &plan));
        prop_assert_eq!(again.dropped, plan.dropped);
    }
}

/// A street with a row that is over its budget, and a service road north of it with `houses` houses in a row close to
/// each other, of which the density leaves some out.
fn a_service_road_with(density: f64, houses: i64) -> Town {
    let mut town = Town::new(density);
    town.road(1, "residential", &[(-160.0, 0.0), (160.0, 0.0)]);
    town.row(10, (-152.0, 10.0), 20, 16.0);
    town.road(2, "service", &[(0.0, 0.0), (0.0, 200.0)]);
    #[expect(clippy::cast_precision_loss, reason = "small whole numbers in a test")]
    for k in 0..houses {
        town.house(100 + k, (10.0, 60.0 + 12.0 * (k as f64)));
        town.driveway(
            200 + k,
            &[
                (0.0, 60.0 + 12.0 * (k as f64)),
                (4.0, 60.0 + 12.0 * (k as f64)),
            ],
        );
    }
    town
}

#[test]
fn a_road_and_a_driveway_go_with_the_houses_the_density_drops_and_stay_with_the_others() {
    let (mut kept, mut lost) = (0, 0);
    for density in [0.02, 0.05, 0.1, 0.155, 0.25] {
        let town = a_service_road_with(density, 8);
        let plan = town.plan();
        for k in 0..8_i64 {
            let stands = town.why(&plan, BuildingId::Way(100 + k)).is_none();
            let driveway = plan
                .changes
                .driveways
                .get(&format!("osm/way/{}/0", 200 + k));
            let went = matches!(driveway, Some(Extent::Remove));
            assert_eq!(
                went, !stands,
                "at {density} house {k} stands: {stands}, its driveway: {driveway:?}"
            );
            if stands {
                kept += 1;
            } else {
                lost += 1;
            }
        }
    }
    assert!(kept > 0 && lost > 0, "{kept} stand, {lost} do not");
}

#[test]
fn a_smaller_model_is_taken_where_the_budget_is_used_up() {
    // a density of 0: the houses that stand alone stay over the budget, and variety may still make them smaller
    let mut town = Town::new(0.0);
    town.models
        .push(a_model("house_small.p3d", Category::House, 9.6, 7.8));
    town.road(1, "residential", &[(-200.0, 0.0), (200.0, 0.0)]);
    town.row(10, (-160.0, 12.0), 10, 30.0);
    let plan = town.plan();
    assert_eq!(plan.groups[0].kind, GroupKind::Village);
    assert_eq!(town.chosen(&plan).len(), 10, "nobody is crowded");
    assert!(
        plan.chosen
            .iter()
            .flatten()
            .filter_map(|chosen| chosen.built.as_ref())
            .any(|built| paths_of(built) == ["house_small.p3d"]),
        "no house took the smaller model"
    );
}

proptest! {
    /// Whatever goes on at the roads, no side of a street is given more fronts than it holds, by the roads as the plan
    /// leaves them, and no group more ground than its budget (design 6.4, rules 5 and 8, and 6.5, rule 5).
    #[test]
    fn no_side_of_a_street_is_overfilled_by_the_roads_as_they_end(
        houses in proptest::collection::vec((0.0..60.0_f64, 0.0..70.0_f64), 9..30),
        density in 0.05..0.9_f64,
        lane in 5.0..55.0_f64,
        top in 20.0..45.0_f64,
    ) {
        let mut town = Town::new(density);
        town.models.push(a_model("house_big.p3d", Category::House, 10.8, 8.6));
        town.models.push(a_model("house_long.p3d", Category::House, 10.9, 7.5));
        town.road(1, "residential", &[(0.0, 0.0), (60.0, 0.0)]);
        town.road(2, "service", &[(lane, 6.0), (lane, top)]);
        town.road(3, "residential", &[(0.0, 60.0), (30.0, 60.0)]);
        for (n, &at) in houses.iter().enumerate() {
            #[expect(clippy::cast_possible_wrap, reason = "small whole numbers in a test")]
            town.house(n as i64 + 1, at);
        }
        sides_hold(&town.plan());
    }
}

#[test]
fn every_side_of_a_stretch_is_as_long_as_it() {
    let ways = crossed_streets();
    let graph = build_graph(&ways);
    let lengths = side_lengths(&graph);
    assert_eq!(
        lengths.len(),
        2 * graph.stretches.len(),
        "a side each way of every stretch"
    );
    for stretch in &graph.stretches {
        let len = polyline_length(&stretch.points);
        for left in [true, false] {
            let side = SideId {
                stretch: stretch.id.clone(),
                left,
            };
            assert!(
                near(lengths[&side], len),
                "{side:?}: {} of {len}",
                lengths[&side]
            );
        }
    }
    for len in lengths.values() {
        // the graph splits the two ways at their crossing: four stretches of 200 m
        assert!(near(*len, 200.0), "{len}");
    }
}

/// The ways that have a road left after the plan.
fn ways_left(town: &Town, plan: &BuildingPlan<'_>) -> BTreeSet<i64> {
    (apply(&town.graph, &plan.changes).stretches.iter())
        .flat_map(|s| stretch_ways(&s.id))
        .collect()
}

/// A town at 1:2 on both sides of a main road: a long street with houses to the north, whose houses want to stay, and
/// behind it houses that no street stands at.
fn street_and_yard() -> Town {
    let mut town = Town::new(0.08);
    town.scale.horizontal = 0.5;
    town.street(
        1,
        "primary",
        &[1, 2, 3],
        &[(-900.0, 0.0), (0.0, 0.0), (900.0, 0.0)],
    );
    town.street(2, "residential", &[2, 4], &[(0.0, 0.0), (0.0, 300.0)]);
    town.street(3, "residential", &[4, 5], &[(0.0, 300.0), (200.0, 300.0)]);
    for n in 0..18_i32 {
        let y = 12.0 + 16.0 * f64::from(n);
        let id = 100 + i64::from(n);
        town.tagged(id, (-9.0, y), HOUSE);
        town.tagged(100 + id, (9.0, y), HOUSE);
        // behind the rows, further from the street than a house stands at it, and no further than the placing moves one
        town.tagged(200 + id, (31.0, y), HOUSE);
    }
    town
}

#[test]
fn on_a_smaller_map_every_ordinary_house_belongs_to_a_street_that_stays() {
    for horizontal in [1.0 / 3.0, 0.5, 1.0 / 1.5, 0.8] {
        let mut town = street_and_yard();
        town.scale.horizontal = horizontal;
        let plan = town.plan();
        let left: BTreeSet<String> = (apply(&town.graph, &plan.changes).stretches.iter())
            .map(|s| s.id.clone())
            .collect();
        let mut many = 0;
        for (i, chosen) in plan.chosen.iter().enumerate() {
            if chosen.as_ref().is_none_or(|one| one.role != Role::Main) {
                continue;
            }
            let foot = plan.feet[i].as_ref().expect("a house in a yard");
            assert!(left.contains(&foot.side.stretch), "{foot:?} is gone");
            many += 1;
        }
        assert!(many > 10, "{many} houses at {horizontal}");
        // the others of those streets wait for a place one of these does not find, and are told as left out
        assert_ne!(plan.reserve.len(), 0);
        for one in &plan.reserve {
            assert!(plan.chosen[one.site].is_none() && plan.feet[one.site].is_some());
            let id = town.read.sites[one.site].id;
            assert!(plan.dropped.contains(&(id, DropReason::Density)), "{id:?}");
        }
    }
}

#[test]
fn at_full_scale_there_is_no_reserve() {
    let mut town = street_and_yard();
    town.scale.horizontal = 1.0;
    let plan = town.plan();
    assert!(plan.reserve.is_empty() && plan.streets.is_empty());
}

/// A town at 1:2 with two ways to the end of its street, 12 map metres apart: the net keeps way 2 and takes ways 3
/// and 4.
fn two_side_by_side() -> Town {
    let mut town = Town::new(0.155);
    town.scale.horizontal = 0.5;
    town.street(
        1,
        "primary",
        &[1, 8, 2, 3, 4],
        &[
            (-900.0, 0.0),
            (-200.0, 0.0),
            (0.0, 0.0),
            (12.0, 0.0),
            (900.0, 0.0),
        ],
    );
    town.street(2, "residential", &[2, 5], &[(0.0, 0.0), (0.0, 112.0)]);
    town.street(3, "residential", &[3, 6], &[(12.0, 0.0), (12.0, 120.0)]);
    town.street(4, "residential", &[5, 6], &[(0.0, 112.0), (12.0, 120.0)]);
    town.street(5, "residential", &[5, 7], &[(0.0, 112.0), (0.0, 400.0)]);
    // a long way round, which makes a block of the ground west of the two
    town.street(
        6,
        "residential",
        &[8, 9, 7],
        &[(-200.0, 0.0), (-200.0, 400.0), (0.0, 400.0)],
    );
    town.street(7, "residential", &[7, 10], &[(0.0, 400.0), (0.0, 440.0)]);
    for n in 0..24_i32 {
        let y = 12.0 + 16.0 * f64::from(n);
        let id = 100 + i64::from(n);
        town.tagged(id, (-9.0, y), HOUSE);
        town.tagged(100 + id, (21.0, y), HOUSE);
    }
    // the block between the two is one to the rule, as a house stands in it
    town.tagged(500, (6.0, 60.0), HOUSE);
    town.tagged(900, (9.0, 396.0), &[("building", "church")]);
    town
}

#[test]
fn of_two_streets_side_by_side_the_last_way_stays() {
    // the rule of the narrow blocks must not take the one the net keeps as if the other were still there
    let town = two_side_by_side();
    let plan = town.plan();
    let left = ways_left(&town, &plan);
    assert!(!left.contains(&3), "the net keeps one of the two: {left:?}");
    assert!(left.contains(&5) && left.contains(&2), "{left:?}");
}

#[test]
fn a_driveway_goes_with_the_street_the_net_takes() {
    let mut town = two_side_by_side();
    // a church between way 5 and a driveway that begins where ways 3 and 4 meet, nearer to the driveway
    (town.features).push(feature(
        50,
        DRIVEWAY,
        &[6, 51],
        &[(12.0, 120.0), (12.0, 160.0)],
    ));
    town.ways.push(OsmWay {
        id: 50,
        tags: tags_of(DRIVEWAY),
        nodes: Vec::new(),
        points: Vec::new(),
    });
    town.roads();
    town.tagged(901, (21.0, 150.0), &[("building", "church")]);
    let plan = town.plan();
    let left = ways_left(&town, &plan);
    assert!(!left.contains(&3) && !left.contains(&4), "{left:?}");
    let extent = plan.changes.driveways.get("osm/way/50/0");
    assert_eq!(extent, Some(&Extent::Remove), "it hangs on nothing");
}

/// A village at 1:1.05 (a map at 0.95 of the ground): a short street west to east, and off it a stub going north to
/// one house only, which a church 15 map metres further east crowds. The sheds of the yard hold the group together
/// along the stub. That house is the one the budget leaves out for the density, and the roads cut the stub back behind
/// the houses of the street, so it has no street any more once the roads are done with.
fn a_village_with_a_stub() -> Town {
    let mut town = Town::new(0.088);
    town.scale.horizontal = 0.95;
    let east = [(-60.0, 0.0), (0.0, 0.0), (60.0, 0.0)];
    let nodes = Town::nodes(1, &east);
    town.street(1, "residential", &nodes, &east);
    // the stub hangs on the node of the street at its middle
    let middle = nodes
        .get(1)
        .copied()
        .expect("the node at the middle of the street");
    town.street(
        2,
        "residential",
        &[middle, 201],
        &[(0.0, 0.0), (0.0, 110.0)],
    );
    // the house the stub reaches, and the church that crowds it, which stands beside no street
    town.house(100, (45.0, 110.0));
    town.tagged(300, (60.0, 110.0), &[("building", "church")]);
    // the sheds along the stub, which no street needs to serve and which hold the group together
    for (at, y) in [20.0, 45.0, 70.0, 95.0].into_iter().enumerate() {
        #[expect(clippy::cast_possible_wrap, reason = "a handful of sheds in a test")]
        let id = 310 + at as i64;
        town.tagged(id, (20.0, y), SHED);
    }
    // the houses of the street itself
    for (at, x) in [-40.0, -18.0, 18.0, 40.0].into_iter().enumerate() {
        #[expect(clippy::cast_possible_wrap, reason = "a handful of houses in a test")]
        let id = 200 + at as i64;
        town.house(id, (x, 12.0));
    }
    town
}

#[test]
fn a_house_that_leaves_the_list_leaves_its_decision_with_its_site() {
    let town = a_village_with_a_stub();
    let plan = town.plan();
    let left = ways_left(&town, &plan);
    assert!(left.contains(&1), "the street stays: {left:?}");
    // the stub is cut back behind the houses of the street, so that house 100 has no street any more
    let kept = plan.changes.stretches.get("2:101-201");
    assert!(
        matches!(kept.and_then(|c| c.extent), Some((_, Extent::Cut { to_m, .. })) if to_m < 20.0),
        "the stub is cut back: {kept:?}"
    );
    assert_eq!(
        town.why(&plan, BuildingId::Way(100)),
        Some(DropReason::Density),
        "house 100"
    );
    assert!(
        town.chosen(&plan).contains(&BuildingId::Way(300)),
        "the church stands: {:?}",
        town.why(&plan, BuildingId::Way(300))
    );
}
