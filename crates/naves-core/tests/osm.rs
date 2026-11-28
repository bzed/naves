// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Behaviour of the OpenStreetMap land polygon reader.

use std::collections::BTreeMap;
use std::path::PathBuf;

use naves_core::landcover::GeoWindow;
use naves_core::osm::{LandPolygon, RawWay, assemble, read_land, read_land_from_bytes};
use naves_core::surface::SurfaceClass;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/osm/koenigssee.osm.pbf")
}

fn koenigssee_window() -> GeoWindow {
    GeoWindow {
        south: 47.54,
        west: 12.96,
        north: 47.56,
        east: 12.99,
    }
}

fn way(nodes: &[i64]) -> RawWay {
    RawWay {
        nodes: nodes.to_vec(),
        inner: false,
    }
}

fn inner(nodes: &[i64]) -> RawWay {
    RawWay {
        nodes: nodes.to_vec(),
        inner: true,
    }
}

/// Nodes 1 to 4 are a square of 10 degrees, 5 to 8 a small square inside it, 9 and 10 sit on the outer edge.
fn nodes() -> BTreeMap<i64, (f64, f64)> {
    BTreeMap::from([
        (1, (0.0, 0.0)),
        (2, (0.0, 10.0)),
        (3, (10.0, 10.0)),
        (4, (10.0, 0.0)),
        (5, (4.0, 4.0)),
        (6, (4.0, 6.0)),
        (7, (6.0, 6.0)),
        (8, (6.0, 4.0)),
        (9, (0.0, 5.0)),
        (10, (5.0, 0.0)),
    ])
}

#[test]
fn way_rings_close() {
    let rings = assemble(&[way(&[1, 2, 3, 4, 1])], &nodes());
    assert_eq!(rings.skipped, 0);
    assert_eq!(rings.polygons.len(), 1);
    let (outer, holes) = &rings.polygons[0];
    assert_eq!(outer.len(), 5);
    assert_eq!(outer.first(), outer.last());
    assert_eq!(holes.len(), 0);
}

#[test]
fn split_outer_ring_is_joined() {
    // three ways, one of them reversed, given out of order: 1-9-2-3 | 4-3 | 4-10-1
    let ways = [way(&[4, 10, 1]), way(&[1, 9, 2, 3]), way(&[4, 3])];
    let rings = assemble(&ways, &nodes());
    assert_eq!(rings.skipped, 0);
    assert_eq!(rings.polygons.len(), 1);
    let (outer, _) = &rings.polygons[0];
    assert_eq!(
        outer.len(),
        7,
        "six corners and the closing point: {outer:?}"
    );
    assert_eq!(outer.first(), outer.last());
}

#[test]
fn inner_ring_becomes_a_hole() {
    let ways = [way(&[1, 2, 3, 4, 1]), inner(&[5, 6, 7, 8, 5])];
    let rings = assemble(&ways, &nodes());
    assert_eq!(rings.skipped, 0);
    assert_eq!(rings.polygons.len(), 1);
    let (outer, holes) = &rings.polygons[0];
    assert_eq!(outer.len(), 5);
    assert_eq!(holes.len(), 1);
    assert_eq!(holes[0].len(), 5);
}

#[test]
fn an_inner_ring_outside_every_outer_ring_is_skipped_and_counted() {
    let far: BTreeMap<_, _> = nodes()
        .into_iter()
        .chain([(21, (50.0, 50.0)), (22, (50.0, 51.0)), (23, (51.0, 51.0))])
        .collect();
    let ways = [way(&[1, 2, 3, 4, 1]), inner(&[21, 22, 23, 21])];
    let rings = assemble(&ways, &far);
    assert_eq!(rings.polygons.len(), 1);
    assert_eq!(rings.polygons[0].1, [] as [Vec<(f64, f64)>; 0]);
    assert_eq!(rings.skipped, 1);
}

#[test]
fn unclosed_ring_is_skipped_and_counted() {
    // what an extract that cuts a lake leaves behind: a way that never comes back to its start
    let rings = assemble(&[way(&[1, 2, 3])], &nodes());
    assert_eq!(
        rings.polygons,
        [] as [(Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>); 0]
    );
    assert_eq!(rings.skipped, 1);
}

#[test]
fn missing_node_is_skipped_and_counted() {
    let mut known = nodes();
    known.remove(&3);
    let rings = assemble(&[way(&[1, 2, 3, 4, 1])], &known);
    assert_eq!(
        rings.polygons,
        [] as [(Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>); 0]
    );
    assert_eq!(rings.skipped, 1);
}

#[test]
fn a_ring_of_fewer_than_three_corners_is_skipped_and_counted() {
    let rings = assemble(&[way(&[1, 2, 1])], &nodes());
    assert_eq!(
        rings.polygons,
        [] as [(Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>); 0]
    );
    assert_eq!(rings.skipped, 1);
}

/// Even-odd test of a (lat, lon) point against a polygon with holes.
fn contains(polygon: &LandPolygon, lat: f64, lon: f64) -> bool {
    let crossings = |ring: &[(f64, f64)]| {
        let mut inside = false;
        for pair in ring.windows(2) {
            let [(lat_a, lon_a), (lat_b, lon_b)] = *pair else {
                continue;
            };
            if (lat_a > lat) != (lat_b > lat) {
                let at = lon_a + (lat - lat_a) / (lat_b - lat_a) * (lon_b - lon_a);
                if lon < at {
                    inside = !inside;
                }
            }
        }
        inside
    };
    crossings(&polygon.outer) && !polygon.holes.iter().any(|h| crossings(h))
}

#[test]
fn fixture_has_the_koenigssee() {
    let land = read_land(&[fixture()], koenigssee_window()).unwrap();
    let lake: Vec<_> = land
        .polygons
        .iter()
        .filter(|p| contains(p, 47.5534, 12.9765))
        .collect();
    assert_eq!(lake.len(), 1, "polygons at the lake: {}", lake.len());
    assert_eq!(lake[0].class, SurfaceClass::Soil);
    assert_eq!(lake[0].priority, 3, "water");
}

#[test]
fn irrelevant_tags_are_ignored() {
    // the fixture also holds natural=wood and landuse=forest areas: they are not read
    let land = read_land(&[fixture()], koenigssee_window()).unwrap();
    assert_ne!(land.polygons, [] as [naves_core::osm::LandPolygon; 0]);
    assert!(
        land.polygons
            .iter()
            .all(|p| matches!(p.class, SurfaceClass::Soil | SurfaceClass::Rock)),
        "only water, rock and built-up areas are read"
    );
}

#[test]
fn elements_outside_the_window_are_dropped() {
    let far = GeoWindow {
        south: 10.0,
        west: 10.0,
        north: 10.1,
        east: 10.1,
    };
    let land = read_land(&[fixture()], far).unwrap();
    assert_eq!(land.polygons, [] as [naves_core::osm::LandPolygon; 0]);
}

#[test]
fn result_does_not_depend_on_order() {
    let a = read_land(&[fixture()], koenigssee_window()).unwrap();
    let b = read_land(&[fixture()], koenigssee_window()).unwrap();
    assert_eq!(a, b);
    let bytes = std::fs::read(fixture()).unwrap();
    assert_eq!(
        read_land_from_bytes(&bytes, koenigssee_window()).unwrap(),
        a
    );
}

#[test]
fn a_missing_file_names_itself() {
    let err = read_land(
        &[PathBuf::from("/nonexistent/x.osm.pbf")],
        koenigssee_window(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("x.osm.pbf"), "{err}");
}

#[test]
fn damaged_files_are_errors_not_panics() {
    let good = std::fs::read(fixture()).unwrap();
    assert!(read_land_from_bytes(b"not a pbf", koenigssee_window()).is_err());
    assert!(read_land_from_bytes(&good[..good.len() / 2], koenigssee_window()).is_err());
    // flip bytes all over the file; every outcome is Ok or Err
    for step in [7_usize, 13, 101] {
        let mut bytes = good.clone();
        for i in (0..bytes.len()).step_by(step) {
            bytes[i] ^= 0xa5;
        }
        let _ = read_land_from_bytes(&bytes, koenigssee_window());
    }
}

#[test]
#[ignore = "needs a large OSM extract: set NAVES_BIG_OSM to a .osm.pbf"]
fn a_regional_extract_is_read() {
    let path = PathBuf::from(std::env::var("NAVES_BIG_OSM").unwrap());
    let land = read_land(&[path], koenigssee_window()).unwrap();
    assert!(land.polygons.iter().any(|p| contains(p, 47.5534, 12.9765)));
}

fn lake_polygons(files: &[&str]) -> Result<usize, naves_core::osm::OsmError> {
    let paths: Vec<PathBuf> = files
        .iter()
        .map(|name| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/osm")
                .join(name)
        })
        .collect();
    Ok(read_land(&paths, koenigssee_window())?
        .polygons
        .iter()
        .filter(|p| contains(p, 47.5534, 12.9765))
        .count())
}

#[test]
fn a_polygon_cut_in_each_file_is_whole_together() {
    // each extract has only part of the lake's ways: alone it cannot close the ring
    assert_eq!(
        lake_polygons(&["koenigssee_north.osm.pbf"]).unwrap(),
        0,
        "north alone"
    );
    assert_eq!(
        lake_polygons(&["koenigssee_south.osm.pbf"]).unwrap(),
        0,
        "south alone"
    );
    assert_eq!(
        lake_polygons(&["koenigssee_north.osm.pbf", "koenigssee_south.osm.pbf"]).unwrap(),
        1,
        "together"
    );
    assert_eq!(
        lake_polygons(&["koenigssee_south.osm.pbf", "koenigssee_north.osm.pbf"]).unwrap(),
        1,
        "in the other order"
    );
}

#[test]
fn cut_polygons_far_from_the_window_are_not_counted() {
    let cut = vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/osm/koenigssee_cut.osm.pbf"),
    ];
    let far = GeoWindow {
        south: 10.0,
        west: 10.0,
        north: 10.1,
        east: 10.1,
    };
    assert_eq!(
        read_land(&cut, far).unwrap().skipped_rings,
        0,
        "nothing of it is on this map"
    );
    assert!(
        read_land(&cut, koenigssee_window()).unwrap().skipped_rings > 0,
        "the cut lake is on this map"
    );
}

// --- highway ways -------------------------------------------------------------------------------------------------

use naves_core::osm::{OsmWays, read_ways, read_ways_from_bytes};

fn schoenau() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/osm/schoenau.osm.pbf")
}

fn schoenau_cut() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/osm/schoenau_cut.osm.pbf")
}

fn village_window() -> GeoWindow {
    GeoWindow {
        south: 47.596,
        west: 12.978,
        north: 47.606,
        east: 12.992,
    }
}

/// The tags `read_ways` keeps: the ones the road classification reads.
const KEPT_TAGS: [&str; 14] = [
    "highway",
    "tracktype",
    "surface",
    "smoothness",
    "service",
    "sac_scale",
    "trail_visibility",
    "bridge",
    "tunnel",
    "area",
    "waterway",
    "junction",
    "layer",
    "foot",
];

#[expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]
fn ways_of(path: PathBuf, window: GeoWindow) -> OsmWays {
    read_ways(&[path], window).unwrap()
}

#[test]
fn the_village_has_a_main_road() {
    let found = ways_of(schoenau(), village_window());
    assert!(found.ways.len() > 100, "{} ways", found.ways.len());
    let secondary: Vec<_> = found
        .ways
        .iter()
        .filter(|w| w.tags.get("highway").map(String::as_str) == Some("secondary"))
        .collect();
    assert_ne!(secondary.len(), 0);
    for w in &found.ways {
        assert_eq!(w.nodes.len(), w.points.len(), "way {}", w.id);
        assert!(w.nodes.len() >= 2, "way {}", w.id);
        assert!(
            w.tags.contains_key("highway") || w.tags.contains_key("waterway"),
            "way {}",
            w.id
        );
    }
    // in id order, each once
    assert!(found.ways.windows(2).all(|p| p[0].id < p[1].id));
}

#[test]
fn only_the_tags_the_classification_reads_are_kept() {
    let found = ways_of(schoenau(), village_window());
    let mut seen = std::collections::BTreeSet::new();
    for w in &found.ways {
        for key in w.tags.keys() {
            assert!(KEPT_TAGS.contains(&key.as_str()), "unexpected tag {key}");
            seen.insert(key.clone());
        }
    }
    assert!(seen.contains("tracktype") && seen.contains("bridge") && seen.contains("sac_scale"));
    // `foot=*` is read from real OSM input (the step that removes sidepaths needs `foot=use_sidepath`)
    assert!(seen.contains("foot"), "foot is not kept: {seen:?}");
}

#[test]
fn ways_with_missing_nodes_are_counted_and_left_out() {
    // the cut keeps the ways but only the nodes inside the box
    let found = ways_of(schoenau_cut(), village_window());
    assert!(found.skipped > 0, "{found:?}");
    assert_ne!(found.ways.len(), 0);
    // 22 highway ways, a river and a stream
    assert_eq!(found.ways.len() + found.skipped, 24);
}

#[test]
fn ways_far_from_the_window_are_not_read() {
    let far = GeoWindow {
        south: 10.0,
        west: 10.0,
        north: 10.1,
        east: 10.1,
    };
    let found = ways_of(schoenau(), far);
    assert_eq!(found.ways.len(), 0);
    assert_eq!(found.skipped, 0);
}

#[test]
fn the_order_and_the_repeats_of_the_files_do_not_matter() {
    let a = read_ways(&[schoenau(), schoenau_cut()], village_window()).unwrap();
    let b = read_ways(&[schoenau_cut(), schoenau(), schoenau()], village_window()).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.ways, ways_of(schoenau(), village_window()).ways);
}

#[test]
fn ways_of_a_damaged_file_are_an_error() {
    let bytes = std::fs::read(schoenau_cut()).unwrap();
    assert!(read_ways_from_bytes(&bytes, village_window()).is_ok());
    assert!(read_ways_from_bytes(&bytes[..bytes.len() / 2], village_window()).is_err());
    let mut damaged = bytes.clone();
    for b in damaged.iter_mut().skip(40).step_by(7) {
        *b ^= 0x5a;
    }
    // an error or a (different) result, never a panic
    drop(read_ways_from_bytes(&damaged, village_window()));
    assert!(read_ways_from_bytes(b"not a pbf", village_window()).is_err());
}

#[test]
fn a_missing_file_names_the_file() {
    let e = read_ways(&[PathBuf::from("/nonexistent/x.osm.pbf")], village_window()).unwrap_err();
    assert!(e.to_string().contains("x.osm.pbf"), "{e}");
}

#[test]
fn streams_rivers_and_canals_are_read_with_the_roads() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/osm/waterways.osm.pbf");
    let window = GeoWindow {
        south: 47.596,
        west: 12.978,
        north: 47.606,
        east: 12.992,
    };
    let found = ways_of(path, window);
    // the track (1), streams (2, 4, 5, 6, 10), river (7) and canal (8); not the ditch (3) or the drain (9)
    let ids: Vec<i64> = found.ways.iter().map(|w| w.id).collect();
    assert_eq!(ids, vec![1, 2, 4, 5, 6, 7, 8, 10]);
    let culvert = &found.ways[2];
    assert_eq!(
        culvert.tags.get("tunnel").map(String::as_str),
        Some("culvert")
    );
    assert_eq!(
        culvert.tags.get("waterway").map(String::as_str),
        Some("stream")
    );
}

// --- lots ---------------------------------------------------------------------------------------------------------

fn lots_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/osm")
        .join(name)
}

fn lots_window() -> GeoWindow {
    GeoWindow {
        south: 47.59,
        west: 12.97,
        north: 47.61,
        east: 13.0,
    }
}

#[test]
fn lots_are_read_with_their_tags() {
    let land = read_land(&[lots_fixture("lots.osm.pbf")], lots_window()).unwrap();
    let ways: Vec<_> = land.lots.iter().filter(|l| !l.relation).collect();
    let ids: Vec<i64> = ways.iter().map(|l| l.id).collect();
    // parking, camp site, caravan site, rest area, bus parking, a layered building; not the bay and not the pitch
    assert_eq!(ids, [101, 102, 103, 104, 105, 109]);
    let parking = ways[0];
    assert_eq!(parking.part, 0);
    assert_eq!(parking.outer.len(), 5);
    assert_eq!(parking.outer.first(), parking.outer.last());
    assert_eq!(
        parking.tags,
        std::collections::BTreeMap::from([
            ("amenity".to_string(), "parking".to_string()),
            ("parking".to_string(), "surface".to_string()),
            ("surface".to_string(), "asphalt".to_string()),
        ]),
        "the name is not kept"
    );
    assert_eq!(
        ways[1].tags.get("tourism").map(String::as_str),
        Some("camp_site")
    );
    assert_eq!(
        ways[2].tags.get("caravan_site:type").map(String::as_str),
        Some("parking_lot")
    );
    assert_eq!(
        ways[3].tags.get("highway").map(String::as_str),
        Some("rest_area")
    );
    assert_eq!(
        ways[4].tags.get("amenity").map(String::as_str),
        Some("tourist_bus_parking")
    );
}

#[test]
fn a_multipolygon_lot_gives_one_polygon_per_outer_ring() {
    let land = read_land(&[lots_fixture("lots.osm.pbf")], lots_window()).unwrap();
    let parts: Vec<_> = land.lots.iter().filter(|l| l.relation).collect();
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|p| p.id == 900));
    assert_eq!(parts.iter().map(|p| p.part).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(
        parts[0].holes.len(),
        1,
        "the hole is on the ring that contains it"
    );
    assert_eq!(parts[1].holes.len(), 0);
    assert_eq!(
        parts[0].tags.get("access").map(String::as_str),
        Some("customers")
    );
    assert!(!parts[0].tags.contains_key("ref"));
    // ways first, relations after them
    let relation_at = land.lots.iter().position(|l| l.relation).unwrap();
    assert!(land.lots[relation_at..].iter().all(|l| l.relation));
}

#[test]
fn lots_do_not_change_the_other_polygons_or_depend_on_the_file_order() {
    let lots = lots_fixture("lots.osm.pbf");
    let water = lots_fixture("water_only.osm.pbf");
    let with = read_land(std::slice::from_ref(&lots), lots_window()).unwrap();
    let without = read_land(std::slice::from_ref(&water), lots_window()).unwrap();
    assert_eq!(with.polygons.len(), 1);
    assert_eq!(with.polygons, without.polygons);
    assert_eq!(without.lots, []);
    let ab = read_land(&[lots.clone(), water.clone()], lots_window()).unwrap();
    let ba = read_land(&[water, lots], lots_window()).unwrap();
    assert_eq!(ab, ba);
    assert_eq!(ab.lots, with.lots);
}

#[test]
fn lots_outside_the_window_are_dropped() {
    let far = GeoWindow {
        south: 10.0,
        west: 10.0,
        north: 10.1,
        east: 10.1,
    };
    let land = read_land(&[lots_fixture("lots.osm.pbf")], far).unwrap();
    assert_eq!(land.lots, []);
}

#[test]
fn layer_building_and_location_are_kept() {
    let land = read_land(&[lots_fixture("lots.osm.pbf")], lots_window()).unwrap();
    let layered = land.lots.iter().find(|l| l.id == 109).unwrap();
    assert_eq!(
        layered.tags,
        BTreeMap::from([
            ("amenity".to_string(), "parking".to_string()),
            ("building".to_string(), "yes".to_string()),
            ("layer".to_string(), "-1".to_string()),
            ("location".to_string(), "underground".to_string()),
        ])
    );
}

#[test]
fn a_broken_lot_ring_is_not_a_skipped_land_ring() {
    // an unclosed car park and a sound lake
    let land = read_land(&[lots_fixture("lot_broken.osm.pbf")], lots_window()).unwrap();
    assert_eq!(land.polygons.len(), 1, "the lake");
    assert_eq!(land.lots, []);
    assert_eq!(land.skipped_rings, 0, "the land cover's warning reads this");
    assert_eq!(land.skipped_lot_rings, 1);
}

#[test]
fn a_broken_land_ring_is_not_a_skipped_lot_ring() {
    // an unclosed lake and a sound car park
    let land = read_land(&[lots_fixture("water_broken.osm.pbf")], lots_window()).unwrap();
    assert_eq!(land.polygons, []);
    assert_eq!(land.lots.len(), 1, "the car park");
    assert_eq!(land.skipped_rings, 1);
    assert_eq!(land.skipped_lot_rings, 0);
}

// --- equivalence with the path readers (temporary, removed when they are) ----------------------------------------

mod equivalence {
    use super::*;
    use naves_core::osm::{land_from, ways_from};
    use naves_core::osmcopy::select;
    use naves_core::osmdata::read_copy;
    use naves_formats::osm::OsmData;

    fn fixtures_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/osm")
    }

    fn windows() -> Vec<GeoWindow> {
        vec![
            koenigssee_window(),
            village_window(),
            lots_window(),
            GeoWindow {
                south: 10.0,
                west: 10.0,
                north: 10.1,
                east: 10.1,
            },
        ]
    }

    fn grown(w: GeoWindow) -> GeoWindow {
        GeoWindow {
            south: w.south - 0.01,
            west: w.west - 0.015,
            north: w.north + 0.01,
            east: w.east + 0.015,
        }
    }

    const NAMES: [&str; 14] = [
        "koenigssee",
        "koenigssee_cut",
        "koenigssee_north",
        "koenigssee_south",
        "koenigssee_roads",
        "schoenau",
        "schoenau_cut",
        "lots",
        "lot_broken",
        "water_only",
        "water_broken",
        "waterways",
        "koenigssee",
        "schoenau",
    ];

    #[test]
    fn single_files_give_the_same_ways_and_land() {
        for name in NAMES {
            let path = fixtures_dir().join(format!("{name}.osm.pbf"));
            let data = read_copy(&path).unwrap().0;
            for w in windows() {
                assert_eq!(
                    ways_from(&data, w),
                    read_ways(std::slice::from_ref(&path), w).unwrap(),
                    "ways {name} {w:?}"
                );
                assert_eq!(
                    land_from(&data, w),
                    read_land(std::slice::from_ref(&path), w).unwrap(),
                    "land {name} {w:?}"
                );
            }
        }
    }

    #[test]
    fn edits_fingerprints_unchanged() {
        use naves_core::edits::ways::{FINGERPRINT_KEYS, fingerprint};
        let path = fixtures_dir().join("schoenau.osm.pbf");
        let data = read_copy(&path).unwrap().0;
        let old = read_ways(std::slice::from_ref(&path), village_window()).unwrap();
        let new = ways_from(&data, village_window());
        assert_ne!(new.ways.len(), 0);
        for (a, b) in old.ways.iter().zip(&new.ways) {
            assert_eq!(
                fingerprint(&a.tags, &a.nodes),
                fingerprint(&b.tags, &b.nodes)
            );
            assert!(
                b.tags
                    .keys()
                    .all(|k| FINGERPRINT_KEYS.contains(&k.as_str()))
            );
        }
        assert_eq!(FINGERPRINT_KEYS, naves_core::osm::WAY_TAGS);
    }

    #[test]
    fn selected_files_give_the_same_ways_and_land() {
        let pairs = [
            ["koenigssee_north", "koenigssee_south"],
            ["koenigssee_south", "koenigssee_north"],
            ["schoenau", "schoenau_cut"],
            ["schoenau_cut", "schoenau"],
            ["lots", "water_only"],
        ];
        for pair in pairs {
            let paths: Vec<PathBuf> = pair
                .iter()
                .map(|n| fixtures_dir().join(format!("{n}.osm.pbf")))
                .collect();
            for w in windows() {
                let data = select(&paths, grown(w), &OsmData::default()).unwrap().data;
                assert_eq!(
                    ways_from(&data, w),
                    read_ways(&paths, w).unwrap(),
                    "ways {pair:?} {w:?}"
                );
                assert_eq!(
                    land_from(&data, w),
                    read_land(&paths, w).unwrap(),
                    "land {pair:?} {w:?}"
                );
            }
        }
    }
}
