// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The end-to-end scenarios of the GUI's edits run here in every test run, on a small project with the fake tools:
//! five streets across a 1500 m map whose one gravel track has a 20 m bridge over the Königssee DEM.
//!
//! The scenarios themselves are in [`crate::gui::edit::e2e`]; they take their project folder, project and tools as
//! parameters, and the `#[ignore]`d wrappers there bring the real working example (Berchtesgaden, 2048 m).

use std::collections::BTreeMap;
use std::path::Path;

use naves_core::heightmap::MapGeo;
use naves_core::project::Project;
use naves_export::testing::FakeEnv;
use naves_export::tools::Tools;
use naves_formats::osm::{Node, OsmData, Way};
use naves_formats::osm_pbf::{PbfHeader, write_pbf};

use super::project_at;
use crate::gui::edit::e2e::{
    Check, SYNTHETIC, object_edits, terrain_edits, write_expected, write_object_layers,
    write_terrain_layers,
};

/// What a check runs on: its project folder, the project and the tools it is built with.
struct Setup {
    dir: std::path::PathBuf,
    project: Project,
    tools: Tools,
    /// The folder everything lives in, held for the whole check.
    root: tempfile::TempDir,
}

impl Setup {
    /// The folder the images and `expected.json` of a check go to, in the temp folder of the check.
    fn images(&self) -> std::path::PathBuf {
        let out = self.root.path().join("images");
        std::fs::create_dir_all(&out).unwrap();
        out
    }
}

/// The project of a check: the Königssee DEM in a 1500 m map, five streets and one gravel track with a 20 m bridge.
fn setup() -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = project_at(root.path(), 1.0);
    let mut project = Project::load(&dir).unwrap();
    let frame = MapGeo::new(&project).unwrap();
    write_osm(&dir, &frame);
    project.sources.osm = vec!["osm/roads.osm.pbf".into()];
    project.save(&dir).unwrap();
    naves_export::osm_import::import(&dir, &project, false).unwrap();
    let tools = FakeEnv::new(&root.path().join("fake")).unwrap().tools();
    Setup {
        dir,
        project,
        tools,
        root,
    }
}

/// The project's OSM extract in map metres: the ways are drawn in the map's own coordinates.
struct Osm {
    data: OsmData,
    next_node: i64,
    next_way: i64,
}

impl Osm {
    /// A way through the map points `points`, with the tags `tags`.
    fn road(&mut self, frame: &MapGeo, points: &[(f64, f64)], tags: &[(&str, &str)]) {
        let mut nodes = Vec::new();
        for &(x, y) in points {
            let (lat, lon) = frame.to_geo(x, y).unwrap();
            self.next_node += 1;
            self.data.nodes.insert(
                self.next_node,
                Node {
                    id: self.next_node,
                    lat,
                    lon,
                    tags: BTreeMap::new(),
                },
            );
            nodes.push(self.next_node);
        }
        self.next_way += 1;
        self.data.ways.insert(
            self.next_way,
            Way {
                id: self.next_way,
                nodes,
                tags: tags
                    .iter()
                    .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                    .collect(),
            },
        );
    }
}

/// The roads of every check: five 200 m streets far enough apart for five sites, and a 100 m gravel track whose middle
/// 20 m is a bridge, far enough from every street to be replaced on its own.
fn write_osm(dir: &Path, frame: &MapGeo) {
    let mut osm = Osm {
        data: OsmData::default(),
        next_node: 0,
        next_way: 0,
    };
    let street = [("highway", "residential")];
    for (x, y) in [
        (250.0, 250.0),
        (750.0, 250.0),
        (250.0, 750.0),
        (750.0, 750.0),
        (250.0, 1250.0),
    ] {
        osm.road(frame, &[(x - 100.0, y), (x + 100.0, y)], &street);
    }
    let track = [("highway", "track"), ("tracktype", "grade2")];
    let mut bridge = track.to_vec();
    bridge.extend([("bridge", "yes"), ("layer", "1")]);
    osm.road(frame, &[(1100.0, 750.0), (1140.0, 750.0)], &track);
    osm.road(frame, &[(1140.0, 750.0), (1160.0, 750.0)], &bridge);
    osm.road(frame, &[(1160.0, 750.0), (1200.0, 750.0)], &track);

    let mut pbf = Vec::new();
    write_pbf(
        &osm.data,
        &PbfHeader {
            replication_timestamp: None,
            bbox: None,
        },
        &mut pbf,
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("osm")).unwrap();
    std::fs::write(dir.join("osm/roads.osm.pbf"), pbf).unwrap();
}

#[test]
fn the_object_edits_run_on_a_synthetic_project() {
    let setup = setup();
    let done = object_edits(&Check::new(
        &setup.dir,
        &setup.project,
        &setup.tools,
        SYNTHETIC,
    ));
    let report = &done.generated.objects_report;
    assert_eq!(report.placed, 4, "three pieces and the agent's model");
    assert_eq!(report.replaced_bridges, 1, "one bridge replaced");
    assert!(report.broken.is_empty(), "nothing broken: {report:?}");
    assert!(report.outside.is_empty(), "nothing outside: {report:?}");
    assert_eq!(
        done.expected["counts"]["models_in_objects_toml"], 4,
        "the models of edits/objects.toml"
    );

    // the Terrain changes layer, as the wrapper writes it for the example
    let out = setup.images();
    let map_m = setup.project.map_size_m();
    let images = write_object_layers(&out, map_m, &done, 256, 128);
    assert_eq!(images.len(), 3, "the map, the pieces and the bridge");
    for path in &images {
        let image = image::open(path).unwrap();
        assert!(
            image.width() > 0 && image.height() > 0,
            "{} is empty",
            path.display()
        );
    }
    assert_eq!(
        image::open(&images[0]).unwrap().width(),
        256,
        "the map is 256 pixels across"
    );
    let expected = write_expected(&out, &done);
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&expected).unwrap()).unwrap();
    assert_eq!(
        written, done.expected,
        "expected.json is what the check computed"
    );
}

#[test]
fn the_terrain_edits_run_on_a_synthetic_project() {
    let setup = setup();
    let done = terrain_edits(&Check::new(
        &setup.dir,
        &setup.project,
        &setup.tools,
        SYNTHETIC,
    ));
    assert_eq!(done.sites.len(), 5, "five road sites");
    assert_eq!(done.generated.terrain.applied, 5, "five edits applied");
    assert_eq!(done.outlines.len(), 5, "five outlines");

    // the Terrain changes layer of the map and of every site, plain and with the roads and outlines drawn over it
    let out = setup.images();
    let map_m = setup.project.map_size_m();
    let images = write_terrain_layers(&out, map_m, &done, 256, 128);
    assert_eq!(
        images.len(),
        11,
        "the map and two views of each of the five sites"
    );
    for path in &images {
        assert!(
            path.metadata().unwrap().len() > 0,
            "{} is empty",
            path.display()
        );
    }
    assert_eq!(
        image::open(&images[0]).unwrap().width(),
        256,
        "the map is 256 pixels across"
    );
    // the first site's outline is the red of its ground pad: drawn over the site's view, and nowhere else
    let of_colour = |path: &std::path::Path, colour: [u8; 4]| {
        image::open(path)
            .unwrap()
            .to_rgba8()
            .pixels()
            .filter(|pixel| pixel.0 == colour)
            .count()
    };
    let drawn = of_colour(&images[2], [255, 40, 40, 255]);
    let plain = of_colour(&images[1], [255, 40, 40, 255]);
    assert!(
        drawn > plain + 20,
        "the pad's outline is drawn over the first site's view: {drawn} such pixels against {plain}"
    );
}
