// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading and grouping the buildings of OpenStreetMap (design 6.1 to 6.3 of the buildings).
//!
//! Positions in these tests are real metres east and north of the middle of the map.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers may panic"
)]

use std::collections::BTreeMap;

use naves_core::buildings::{
    BUILDING_PRESET, BuildingId, GroupKind, Landuse, ReadSites, Role, groups, read_sites, roles,
};
use naves_core::heightmap::MapGeo;
use naves_core::project::{Project, Scale};
use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};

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

    fn read(&self) -> ReadSites {
        read_sites(&self.osm, &self.frame, self.scale())
    }
}

fn tags_of(tags: &[(&str, &str)]) -> BTreeMap<String, String> {
    tags.iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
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
fn centres_within_55_m_real_make_a_group() {
    let mut map = Map::new(0.5);
    map.house(1, (0.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(2, (54.0, 0.0), 10.0, 8.0, HOUSE);
    map.house(3, (111.0, 0.0), 10.0, 8.0, HOUSE);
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
        map.house(i64::from(i) + 1, (at, at * 0.9), 10.0, 8.0, HOUSE);
    }
    let read = map.read();
    assert_eq!(groups(&read.sites, map.scale()).len(), 1);
}

#[test]
fn the_group_does_not_depend_on_the_scale() {
    for scale in [1.0, 0.5, 1.0 / 3.0] {
        assert_eq!(row_kinds(9, scale), [(GroupKind::Village, 9)], "{scale}");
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
    let build = |order: &[i64]| {
        let mut map = Map::new(0.5);
        for &i in order {
            let east = 30.0 * f64::from(u32::try_from(i).unwrap());
            map.house(
                i,
                (east, 0.0),
                10.0 + f64::from(u32::try_from(i % 3).unwrap()),
                8.0,
                HOUSE,
            );
        }
        // the same place twice: the lower id stays, however it came
        map.house(90, (500.0, 0.0), 10.0, 8.0, HOUSE);
        map.house(91, (500.0, 0.0), 10.0, 8.0, HOUSE);
        let read = map.read();
        let found = groups(&read.sites, map.scale());
        (
            ids(&read),
            found
                .iter()
                .map(|g| (g.kind, g.members.clone()))
                .collect::<Vec<_>>(),
            roles(&read.sites, &found, map.scale()),
        )
    };
    let up = build(&[1, 2, 3, 4, 5, 6]);
    assert!(up.0.contains(&BuildingId::Way(90)) && !up.0.contains(&BuildingId::Way(91)));
    assert_eq!(up, build(&[6, 3, 1, 5, 2, 4]));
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
