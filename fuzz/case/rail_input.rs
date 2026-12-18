// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// One case of the `rail_input` fuzz target, shared (with `include!`) by the target and by the seed test in
// `crates/naves-core/tests/fuzz_seeds.rs`, so that the two cannot drift apart.
//
// The input is JSON: `{"nodes": [[id, lat, lon, {"key": "value"}], ...], "ways": [[id, [node, ...], {...}], ...]}`,
// the OpenStreetMap elements of a map of 4 km around 47 N 12 E. They go the way of the rail stage's input: the
// railway ways, points and platforms of the extract (`rail_ways_from`, `rail_nodes_from`, `rail_platforms_from`), the
// rail features (`rail_features`), and the exact fit of every line of track with the rules and the pieces of its set
// (`fit_line_with` with `FitRules::for_family`, on the synthetic catalog).

mod rail_input_case {
    use std::collections::BTreeMap;

    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::features::{FeatureKind, rail_features};
    use naves_core::heightmap::MapGeo;
    use naves_core::osm::{rail_nodes_from, rail_platforms_from, rail_ways_from};
    use naves_core::project::Project;
    use naves_core::roadfit::{EndGoal, FitRules, Pose, fit_line_with, rail_pieces};
    use naves_formats::osm::{Node, OsmData, Way};

    /// At most this many elements of each kind and points of a line to fit: the case stays quick.
    const MAX_ELEMENTS: usize = 256;

    type Tags = BTreeMap<String, String>;

    fn tags(value: &serde_json::Value) -> Option<Tags> {
        value
            .as_object()?
            .iter()
            .map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect()
    }

    fn parse(data: &[u8]) -> Option<OsmData> {
        let value: serde_json::Value = serde_json::from_slice(data).ok()?;
        let mut osm = OsmData::default();
        for node in value.get("nodes")?.as_array()?.iter().take(MAX_ELEMENTS) {
            let node = node.as_array()?;
            let id = node.first()?.as_i64()?;
            osm.nodes.insert(
                id,
                Node {
                    id,
                    lat: node.get(1)?.as_f64()?,
                    lon: node.get(2)?.as_f64()?,
                    tags: tags(node.get(3)?)?,
                },
            );
        }
        for way in value.get("ways")?.as_array()?.iter().take(MAX_ELEMENTS) {
            let way = way.as_array()?;
            let id = way.first()?.as_i64()?;
            let nodes = way
                .get(1)?
                .as_array()?
                .iter()
                .take(MAX_ELEMENTS)
                .map(serde_json::Value::as_i64)
                .collect::<Option<Vec<_>>>()?;
            osm.ways.insert(
                id,
                Way {
                    id,
                    nodes,
                    tags: tags(way.get(2)?)?,
                },
            );
        }
        Some(osm)
    }

    /// `None` if the input is not a case; otherwise the number of lines of track and how many of them fitted.
    pub fn run(data: &[u8]) -> Option<(usize, usize)> {
        let osm = parse(data)?;
        let project = Project::new("Fuzz", 47.0, 12.0, 4000.0);
        let frame = MapGeo::new(&project).ok()?;
        let window = frame.window(100.0).ok()?;
        let ways = rail_ways_from(&osm, window);
        let _ = rail_nodes_from(&osm, window);
        let _ = rail_platforms_from(&osm, window);
        let catalog = synthetic_catalog();
        let (mut lines, mut fitted) = (0, 0);
        for feature in rail_features(&ways, &frame, project.map_size_m()) {
            let FeatureKind::Rail {
                set, trackbed_only, ..
            } = feature.kind
            else {
                continue;
            };
            let points = &feature.points;
            let (Some(&first), Some(&second), Some(&last)) =
                (points.first(), points.get(1), points.last())
            else {
                continue;
            };
            if trackbed_only {
                continue;
            }
            lines += 1;
            let start = Pose {
                x: first.0,
                y: first.1,
                heading: (second.0 - first.0).atan2(second.1 - first.1),
            };
            let rules = FitRules::for_family(&catalog, set);
            let pieces = rail_pieces(&catalog, set);
            if fit_line_with(points, start, EndGoal::Point(last), &pieces, &rules).is_ok() {
                fitted += 1;
            }
        }
        Some((lines, fitted))
    }
}
