// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// One case of the `rail_input` fuzz target, shared (with `include!`) by the target and by the seed test in
// `crates/naves-core/tests/fuzz_seeds.rs`, so that the two cannot drift apart.
//
// The input is JSON: `{"nodes": [[id, lat, lon, {"key": "value"}], ...], "ways": [[id, [node, ...], {...}], ...]}`,
// the OpenStreetMap elements of a map of 4 km around 47 N 12 E. They go the way of the rail stage's input: the
// railway ways, points and platforms of the extract (`rail_ways_from`, `rail_nodes_from`, `rail_platforms_from`), the
// rail features (`rail_features`), and the exact fit of every line of track with the rules and the pieces of its set
// (`fit_line_with` with `FitRules::for_family`, on the synthetic catalog), and the corridor solve of the line of track
// with a road of 6 m beside it and a second road going on from its end (the two share a node), in both passes (`corridor::solve` with `Params::FIRST` and `Params::SECOND`).

mod rail_input_case {
    use std::collections::BTreeMap;

    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::corridor::{Member, Params, solve};
    use naves_core::features::{FeatureKind, rail_features};
    use naves_core::heightmap::MapGeo;
    use naves_core::osm::{rail_nodes_from, rail_platforms_from, rail_ways_from};
    use naves_core::project::Project;
    use naves_core::roadfit::{EndGoal, FitRules, Pose, fit_line_with, rail_pieces};
    use naves_formats::osm::{Node, OsmData, Way};

    /// At most this many elements of each kind and points of a line to fit: the case stays quick.
    const MAX_ELEMENTS: usize = 256;

    /// At most this many lines of track go through the corridor solve: it is the slow part of the case.
    const MAX_SOLVED: usize = 4;

    /// At most this long a line of track is fitted, in metres: 700.
    ///
    /// A fit of up to `LINEAR_FROM_M` (3.5 km) is the beam search, whose work grows with the square of the line: 3 km of
    /// rail cost 4 s in release. The target is built with `AddressSanitizer`, which costs a factor of 30 to 90 on top,
    /// and slow units of 2026-12-19 and 2026-12-20 (up to 11 s of 3.5 KB) held it for 10 s to more than 120 s. A longer
    /// line is searched in linear work and is not fuzzed here (the unit tests of `roadfit` bound it). A longer line is
    /// counted and not fitted.
    const MAX_FIT_LINE_M: f64 = 700.0;

    /// At most this much of the squared lengths of the lines fitted in one unit, in square metres: 490 000.
    ///
    /// The cost of a unit is the sum over its lines (up to `MAX_ELEMENTS`) of the square of each length, so a cap on one
    /// line does not bound a unit of many. The sum stays within one line of `MAX_FIT_LINE_M`: the most a unit costs is
    /// then what the slowest single line costs (0.2 s in release, 6 to 18 s at the sanitizer's factor in the worst case,
    /// and the units of the corpus took 3 to 6 s). A line that would pass the sum is counted and not fitted.
    const MAX_FIT_BUDGET_M2: f64 = 490_000.0;

    /// Where the road lies beside the track, in metres to the north.
    const ROAD_OFFSET_M: f64 = 3.0;

    /// The length of the road that goes on from the end of the first one, in metres.
    const ONWARD_M: f64 = 40.0;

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
        let mut spent = 0.0;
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
            if lines <= MAX_SOLVED {
                // errors are the point: the solve must return them for input it cannot pose and never panic
                let road: Vec<_> = points.iter().map(|p| (p.0, p.1 + ROAD_OFFSET_M)).collect();
                // a second road goes on from the end of the first one: the node they share (4) is one of a single kind of
                // member, which is the only kind of node the solve poses (a node a road shares with a railway is held)
                let end = road.last().copied().unwrap_or(last);
                let onward = vec![end, (end.0 + ONWARD_M, end.1)];
                let members = [
                    Member::rail("track", points.clone(), [1, 2], 5.0, 115.0),
                    Member::road("road", road, [3, 4], 6.0, 12.0),
                    Member::road("onward", onward, [4, 5], 6.0, 12.0),
                ];
                for params in [Params::FIRST, Params::SECOND] {
                    let _ = solve(&members, &[], None, params);
                }
            }
            let mut length = 0.0;
            for pair in points.windows(2) {
                if let [a, b] = pair {
                    length += (b.0 - a.0).hypot(b.1 - a.1);
                }
            }
            if length > MAX_FIT_LINE_M || spent + length * length > MAX_FIT_BUDGET_M2 {
                continue;
            }
            spent += length * length;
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
