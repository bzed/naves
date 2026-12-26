// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The end-to-end checks of the edits: what a person does with the GUI's tools, made through the same
//! [`EditSession`], built and undone again.
//!
//! [`terrain_edits`] draws five edits next to and across real roads. [`object_edits`] starts from an
//! `edits/overrides.toml` of two entries, places three road pieces, moves one generated piece, deletes another and
//! replaces a bridge span, has an MCP agent place one model through the standalone host, and undoes and redoes every
//! step.
//!
//! Both take their project folder, project and tools as parameters, so that `crates/naves/src/gui/tests/e2e.rs` runs
//! them on a synthetic project with the fake tools in every `make test`, together with the images of the Terrain
//! changes layer and the `expected.json` that the world check of `naves build` compares against — small ones there.
//! The `#[ignore]`d wrappers at the end of this file bring what only the real working example (Berchtesgaden,
//! `terrain_size` 2048) has: the folders from `NAVES_E2E_PROJECT` and `NAVES_E2E_OUT`, and the full-sized images.
//!
//! ```text
//! NAVES_E2E_PROJECT=<copy of the project> NAVES_E2E_OUT=<folder for the images> \
//!   cargo test -p naves --release e2e_terrain_edits -- --ignored --nocapture
//! NAVES_E2E_PROJECT=<copy of the project> NAVES_E2E_OUT=<folder for the images> \
//!   cargo test -p naves --release e2e_object_edits -- --ignored --nocapture
//! ```

#![expect(
    clippy::print_stdout,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "a developer check on real data: it fails loudly and reports what it measured"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use image::Rgba;
use naves_core::edits::objects::{NewBridge, NewObjectEdit};
use naves_core::edits::{
    Attached, BrushTool, By, Earthwork, ElementId, Height, HeightMode, NewModel, NewShape,
    NewStroke, ObjectAction, ObjectEdits, ShapeKind, Stage, TerrainEdits, WayEdits,
};
use naves_core::features::FeatureKind;
use naves_core::objects::{ObjectId, Overrides};
use naves_core::project::Project;
use naves_core::render::{
    LayerData, MapLayer, Overlay, RenderRequest, composite, render_layer, render_topdown,
};
use naves_core::validate::Rule;
use naves_export::generate::{BuiltSpan, Generated, Stages, generate_from, read_source};
use naves_export::tools::Tools;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{Peer, RunningService};
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

use super::EditSession;
use crate::mcp::NavesMcp;
use crate::mcp::host::{Host, StandaloneHost, ToolLocator};

type P = (f64, f64);

/// What a check needs to know about the map it runs on: the sites it picks have to suit it.
pub(crate) struct Tuning {
    /// How far inside the map's edge a site has to lie.
    pub margin_m: f64,
    /// A road site's distance to every other feature's point, and to the other sites, from the clearest to the
    /// closest: the first tier that finds five sites is used.
    pub site_tiers: &'static [(f64, f64)],
    /// How far a slope site has to be from every road point.
    pub clear_m: f64,
}

/// The real working example (Berchtesgaden): a 2048 m map with a dense network of roads.
pub(crate) const EXAMPLE: Tuning = Tuning {
    margin_m: 800.0,
    site_tiers: &[(90.0, 600.0), (60.0, 400.0), (40.0, 300.0), (25.0, 200.0)],
    clear_m: 60.0,
};

/// The project of the tests (the Königssee roads with a drawn bridge, a 1500 m map): the same checks, with the sites
/// nearer to the edge and closer to each other.
pub(crate) const SYNTHETIC: Tuning = Tuning {
    margin_m: 100.0,
    site_tiers: &[(60.0, 400.0), (40.0, 250.0), (25.0, 150.0), (15.0, 100.0)],
    clear_m: 40.0,
};

/// One check's project, the tools it is built with, and what its map allows.
pub(crate) struct Check<'a> {
    dir: &'a Path,
    project: &'a Project,
    tools: &'a Tools,
    tuning: Tuning,
}

impl<'a> Check<'a> {
    /// The check of the project in `dir`, built with `tools` and picking its sites as `tuning` allows.
    pub(crate) fn new(
        dir: &'a Path,
        project: &'a Project,
        tools: &'a Tools,
        tuning: Tuning,
    ) -> Self {
        Self {
            dir,
            project,
            tools,
            tuning,
        }
    }

    /// The build of the project: with the session's source, or — with `None` — with the files as they are, as
    /// `naves build` reads them. Also how long it took.
    fn generate(&self, source: Option<naves_export::generate::Source>) -> (Generated, f64) {
        let t = Instant::now();
        let generated = generate_from(
            self.dir,
            self.project,
            self.tools,
            Stages::DEFAULT,
            source,
            &|m| println!("  {m}"),
        )
        .unwrap();
        (generated, t.elapsed().as_secs_f64())
    }
}

/// The folder named by the environment variable `name`: the wrappers' way in.
fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")))
}

/// A straight stretch of a drivable road that is far from every other road or path: its middle, its unit
/// direction and the feature id.
fn sites(
    generated: &Generated,
    map_m: f64,
    margin: f64,
    clear: f64,
    spacing: f64,
) -> Vec<(P, P, String)> {
    let all: Vec<P> = generated
        .features
        .iter()
        .flat_map(|f| f.points.iter().copied())
        .collect();
    let mut out: Vec<(P, P, String)> = Vec::new();
    println!(
        "{} features, {} drivable roads",
        generated.features.len(),
        generated
            .features
            .iter()
            .filter(|f| matches!(
                f.kind,
                FeatureKind::Road {
                    drivable: true,
                    bridge: false,
                    tunnel: false,
                    ..
                }
            ))
            .count()
    );
    for f in &generated.features {
        let FeatureKind::Road {
            drivable: true,
            bridge: false,
            tunnel: false,
            ..
        } = f.kind
        else {
            continue;
        };
        for w in f.points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            if len < 40.0 {
                continue;
            }
            let mid = (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1));
            if mid.0 < margin || mid.1 < margin || mid.0 > map_m - margin || mid.1 > map_m - margin
            {
                continue;
            }
            let dir = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            // no other feature point within 90 m of the middle, except this road's own neighbours
            let near = all
                .iter()
                .filter(|p| (p.0 - mid.0).hypot(p.1 - mid.1) < clear)
                .count();
            let own = f
                .points
                .iter()
                .filter(|p| (p.0 - mid.0).hypot(p.1 - mid.1) < clear)
                .count();
            if near != own {
                continue;
            }
            let slope = generated.dem.sample(mid.0, mid.1).slope_deg();
            if slope > 20.0 {
                continue;
            }
            // far from the sites already chosen
            if out
                .iter()
                .any(|(m, _, _)| (m.0 - mid.0).hypot(m.1 - mid.1) < spacing)
            {
                continue;
            }
            out.push((mid, dir, f.id.clone()));
            break;
        }
        if out.len() == 5 {
            break;
        }
    }
    out
}

fn geo(frame: &naves_core::heightmap::MapGeo, p: P) -> P {
    frame.to_geo(p.0, p.1).unwrap()
}

fn shape(kind: ShapeKind, stage: Stage) -> NewShape {
    NewShape {
        kind,
        ring: vec![],
        line: vec![],
        width_m: None,
        target: None,
        from: None,
        to: None,
        height_m: None,
        blend_m: 10.0,
        stage,
        attached: None,
        by: By::User,
    }
}

fn edit_files(dir: &Path) -> (String, String) {
    let read = |n: &str| std::fs::read_to_string(dir.join("edits").join(n)).unwrap_or_default();
    (read("ways.toml"), read("terrain.toml"))
}

fn is_empty_edits(dir: &Path) -> bool {
    let (w, t) = edit_files(dir);
    let ways_empty =
        w.trim().is_empty() || WayEdits::parse(&w).is_ok_and(|e| e == WayEdits::default());
    let terrain_empty = t.trim().is_empty()
        || TerrainEdits::parse(&t).is_ok_and(|e| e.shapes.is_empty() && e.strokes.is_empty());
    ways_empty && terrain_empty
}

// ---- the terrain edits --------------------------------------------------------------------------------------

/// What [`terrain_edits`] leaves for the wrapper's images.
pub(crate) struct TerrainCheck {
    /// The build with the five edits.
    pub generated: Generated,
    /// The sites the edits were drawn at: their middle, their direction and the road.
    pub sites: Vec<(P, P, String)>,
    /// The outlines of the edits in map metres: the points, the colour and whether the line closes.
    pub outlines: Vec<(Vec<P>, [u8; 4], bool)>,
}

/// Five edits next to and across the real roads of the project, made through the [`EditSession`] the GUI's tools use:
/// two ground pads, a finish ditch and two brush strokes. Builds the map before and after them, undoes every step and
/// redoes them. Panics when the project has no five sites clear of its roads, which the project of a check must have.
pub(crate) fn terrain_edits(check: &Check<'_>) -> TerrainCheck {
    let dir = check.dir;
    let project = check.project;
    let map_m = project.map_size_m();

    let source = read_source(dir, project).unwrap();
    let frame = source.frame.clone();
    let mut session = EditSession::new(source);
    session.watch(dir);

    println!("baseline generation");
    let (base, base_s) = check.generate(Some((*session.source).clone()));
    let conflicts_before = base
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadConflict)
        .count();
    println!(
        "baseline: {base_s:.0} s, {} violations, {} road_conflict, terrain applied {}",
        base.violations.len(),
        conflicts_before,
        base.terrain.applied
    );

    let mut sites = Vec::new();
    for &(clear, spacing) in check.tuning.site_tiers {
        sites = self::sites(&base, map_m, check.tuning.margin_m, clear, spacing);
        println!("sites with {clear} m clear: {}", sites.len());
        if sites.len() == 5 {
            break;
        }
    }
    assert_eq!(sites.len(), 5, "found only {} road sites", sites.len());
    for (m, d, id) in &sites {
        println!(
            "site {id} at ({:.0}, {:.0}) dir ({:.2}, {:.2})",
            m.0, m.1, d.0, d.1
        );
    }
    let corner = |m: P, d: P, along: f64, across: f64| -> P {
        // map metres: along the road and to its left
        let n = (-d.1, d.0);
        geo(
            &frame,
            (
                m.0 + d.0 * along + n.0 * across,
                m.1 + d.1 * along + n.1 * across,
            ),
        )
    };
    let rect = |m: P, d: P, a: f64, c0: f64, c1: f64| -> Vec<P> {
        vec![
            corner(m, d, -a, c0),
            corner(m, d, a, c0),
            corner(m, d, a, c1),
            corner(m, d, -a, c1),
        ]
    };
    // 1: a ground pad beside the road: its near edge 15 map m from the centre line, 20 map m square
    let (m, d, _) = &sites[0];
    let mut pad_beside = shape(ShapeKind::Pad, Stage::Ground);
    pad_beside.ring = rect(*m, *d, 10.0, 15.0, 35.0);
    pad_beside.target = Some(Height::Offset(0.0));
    // 2: a ground pad across a road, raised 4 m so the road wants another height there
    let (m, d, _) = &sites[1];
    let mut pad_across = shape(ShapeKind::Pad, Stage::Ground);
    pad_across.ring = rect(*m, *d, 14.0, -14.0, 14.0);
    pad_across.target = Some(Height::Offset(4.0));
    // 3: a finish ditch beside a road
    let (m, d, _) = &sites[2];
    let mut ditch = shape(ShapeKind::Ditch, Stage::Finish);
    ditch.line = vec![corner(*m, *d, -25.0, 30.0), corner(*m, *d, 25.0, 30.0)];
    ditch.width_m = Some(4.0);
    ditch.height_m = Some(1.5);
    // 4, 5: a raise and a smooth stroke
    let (m, d, _) = &sites[3];
    let raise = NewStroke {
        tool: BrushTool::Raise,
        points: vec![corner(*m, *d, -15.0, 40.0), corner(*m, *d, 15.0, 40.0)],
        radius_m: 12.0,
        strength: 3.0,
        stage: Stage::Ground,
        by: By::User,
    };
    let (m, d, _) = &sites[4];
    let smooth = NewStroke {
        tool: BrushTool::Smooth,
        points: vec![corner(*m, *d, -15.0, 40.0), corner(*m, *d, 15.0, 40.0)],
        radius_m: 12.0,
        strength: 0.8,
        stage: Stage::Ground,
        by: By::User,
    };
    let outlines: Vec<(Vec<P>, [u8; 4], bool)> = vec![
        (pad_beside.ring.clone(), [255, 40, 40, 255], true),
        (pad_across.ring.clone(), [255, 40, 40, 255], true),
        (ditch.line.clone(), [40, 120, 255, 255], false),
        (raise.points.clone(), [255, 220, 0, 255], false),
        (smooth.points.clone(), [0, 230, 120, 255], false),
    ];

    session
        .apply(dir, |s, _| s.terrain.add_shape(pad_beside).map(drop))
        .unwrap();
    session
        .apply(dir, |s, _| s.terrain.add_shape(pad_across).map(drop))
        .unwrap();
    session
        .apply(dir, |s, _| s.terrain.add_shape(ditch).map(drop))
        .unwrap();
    session
        .apply(dir, |s, _| s.terrain.add_stroke(raise).map(drop))
        .unwrap();
    session
        .apply(dir, |s, _| s.terrain.add_stroke(smooth).map(drop))
        .unwrap();
    assert!(!is_empty_edits(dir));
    println!("edits/terrain.toml:\n{}", edit_files(dir).1);

    println!("generation with five terrain edits");
    let (g, edit_s) = check.generate(Some((*session.source).clone()));
    let conflicts: Vec<_> = g
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadConflict)
        .collect();
    println!(
        "edited: {edit_s:.0} s, terrain applied {}, issues {:?}, {} road_conflict (was {conflicts_before})",
        g.terrain.applied,
        g.terrain.issues,
        conflicts.len()
    );
    for v in &conflicts {
        println!(
            "  road_conflict at ({:.0}, {:.0}): {}",
            v.at.0, v.at.1, v.message
        );
    }
    assert_eq!(g.terrain.applied, 5);
    assert_eq!(g.terrain.issues, []);
    assert!(
        conflicts.iter().any(|v| v.message.contains("hand")),
        "no road_conflict that names hand-shaped ground"
    );

    // undo every step
    for step in (0..5).rev() {
        assert!(session.undo(dir).unwrap());
        println!(
            "undo, {step} edits left, edits empty: {}",
            is_empty_edits(dir)
        );
    }
    assert!(
        is_empty_edits(dir),
        "undo of every step must restore empty edit files"
    );
    let (w, t) = edit_files(dir);
    println!("after undo, ways.toml:\n{w}\nterrain.toml:\n{t}");
    assert!(!session.undo(dir).unwrap());
    // redo all, then undo all again
    for _ in 0..5 {
        assert!(session.redo(dir).unwrap());
    }
    assert!(!is_empty_edits(dir));
    for _ in 0..5 {
        assert!(session.undo(dir).unwrap());
    }
    assert!(is_empty_edits(dir));
    println!("timing: baseline {base_s:.0} s, edited {edit_s:.0} s");

    // the outlines in map metres, for the wrapper to draw: the edits themselves are in map coordinates
    let outlines = outlines
        .iter()
        .map(|(points, colour, closed)| {
            (
                points
                    .iter()
                    .map(|p| frame.to_map(p.0, p.1).unwrap())
                    .collect(),
                *colour,
                *closed,
            )
        })
        .collect();
    TerrainCheck {
        generated: g,
        sites,
        outlines,
    }
}

// ---- the object edits ---------------------------------------------------------------------------------------

/// An rmcp client on one half of a duplex stream to the standalone MCP server of the project folder: the agent of
/// the check, the way `crates/naves/tests/mcp.rs` drives `naves mcp` by name, only without a child process.
struct Agent {
    rt: tokio::runtime::Runtime,
    peer: Peer<RoleClient>,
    /// The client half; dropped with the check, which ends the server too.
    _client: RunningService<RoleClient, ()>,
}

impl Agent {
    /// The server of the project folder in `dir`, on the tools `tools`.
    fn start(dir: &Path, tools: &Tools) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let tools = tools.clone();
        let locate: ToolLocator = Arc::new(move || Ok(tools.clone()));
        let host = Host::Standalone(Box::new(StandaloneHost::new(dir, locate)));
        let (client_half, server_half) = tokio::io::duplex(1 << 20);
        let client = rt.block_on(async {
            tokio::spawn(async move {
                let server = NavesMcp::new(host).serve(server_half).await.unwrap();
                server.waiting().await.unwrap();
            });
            ().serve(client_half).await.unwrap()
        });
        let peer = client.peer().clone();
        Self {
            rt,
            peer,
            _client: client,
        }
    }

    /// Calls the tool `tool` and returns its answer; a refusal of the server is printed and fails the check.
    fn call(&self, tool: &'static str, args: &Value) -> CallToolResult {
        let params =
            CallToolRequestParams::new(tool).with_arguments(args.as_object().unwrap().clone());
        let answer = self
            .rt
            .block_on(async { self.peer.call_tool(params).await })
            .unwrap();
        assert_ne!(
            answer.is_error,
            Some(true),
            "{tool} refused: {}",
            tool_text(&answer)
        );
        answer
    }

    /// The models `query` finds, as `(path, group, length_m, width_m)`.
    fn search(&self, query: &str) -> Vec<Value> {
        let answer = json_of(&self.call("catalog_search", &json!({ "query": query })));
        answer["models"].as_array().unwrap().clone()
    }

    /// The path of the one model `query` finds whose path ends with `ends`.
    fn model(&self, query: &str, ends: &str) -> String {
        let models = self.search(query);
        assert!(
            !models.is_empty(),
            "catalog_search \"{query}\" found nothing"
        );
        let path = models
            .iter()
            .filter_map(|model| model["path"].as_str())
            .find(|path| path.ends_with(ends))
            .unwrap_or_else(|| panic!("catalog_search \"{query}\" found no {ends}: {models:?}"))
            .to_string();
        println!("catalog_search \"{query}\": {path}");
        path
    }
}

fn tool_text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn json_of(result: &CallToolResult) -> Value {
    let text = tool_text(result);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
}

/// The text of `ways.toml`, `terrain.toml` and `objects.toml`; `None` for a file that is not there.
type ThreeFiles = [Option<Vec<u8>>; 3];

/// The three edit files of `dir`.
fn three_files(dir: &Path) -> ThreeFiles {
    ["ways.toml", "terrain.toml", "objects.toml"]
        .map(|name| std::fs::read(dir.join("edits").join(name)).ok())
}

/// The three files as text, for the log.
fn print_three_files(dir: &Path) {
    for name in ["ways.toml", "terrain.toml", "objects.toml"] {
        let text = std::fs::read_to_string(dir.join("edits").join(name))
            .unwrap_or_else(|_| "(not there)\n".to_string());
        println!("edits/{name}:\n{text}");
    }
}

/// Where to put three straight pieces: the steepest fall line of the map that is clear of the edges, its three
/// points 6.5 m apart down the slope, and the heading in degrees clockwise from north. The site keeps `clear`
/// metres from every point of a road or path, so that the pads of the pieces touch no road; a map whose roads leave
/// no such place is searched with half the distance and then with 15 m.
fn steep_site(
    dem: &naves_core::heightmap::Heightmap,
    map_m: f64,
    margin: f64,
    features: &[P],
    clear: f64,
) -> (P, [P; 3], f64) {
    for clear in [clear, clear / 2.0, 15.0] {
        if let Some(found) = steep_site_with(dem, map_m, margin, features, clear) {
            return found;
        }
    }
    panic!("no slope between 12 and 30 degrees on the map, clear of the roads");
}

/// [`steep_site`] with one distance to the roads.
fn steep_site_with(
    dem: &naves_core::heightmap::Heightmap,
    map_m: f64,
    margin: f64,
    features: &[P],
    clear: f64,
) -> Option<(P, [P; 3], f64)> {
    // the road points in cells of `clear` metres, so that a candidate looks only at its neighbours
    let cell = |p: P| ((p.0 / clear) as i32, (p.1 / clear) as i32);
    let mut roads: std::collections::BTreeMap<(i32, i32), Vec<P>> =
        std::collections::BTreeMap::new();
    for &point in features {
        roads.entry(cell(point)).or_default().push(point);
    }
    let clear_of_roads = |at: P| {
        let (cx, cy) = cell(at);
        (-1..=1).all(|dx| {
            (-1..=1).all(|dy| {
                roads.get(&(cx + dx, cy + dy)).is_none_or(|points| {
                    points
                        .iter()
                        .all(|point| (point.0 - at.0).hypot(point.1 - at.1) > clear)
                })
            })
        })
    };
    let mut best: Option<(f64, P)> = None;
    let mut y = margin;
    while y < map_m - margin {
        let mut x = margin;
        while x < map_m - margin {
            let slope = f64::from(dem.sample(x, y).slope_deg());
            if (12.0..=30.0).contains(&slope)
                && best.is_none_or(|(s, _)| slope > s)
                && clear_of_roads((x, y))
            {
                best = Some((slope, (x, y)));
            }
            x += 100.0;
        }
        y += 100.0;
    }
    let (slope, at) = best?;
    let step = 2.0;
    let rise_east = f64::from(dem.sample(at.0 + step, at.1).height)
        - f64::from(dem.sample(at.0 - step, at.1).height);
    let rise_north = f64::from(dem.sample(at.0, at.1 + step).height)
        - f64::from(dem.sample(at.0, at.1 - step).height);
    // down the fall line, in degrees clockwise from north
    let yaw = (-rise_east)
        .atan2(-rise_north)
        .to_degrees()
        .rem_euclid(360.0);
    let (sin, cos) = yaw.to_radians().sin_cos();
    let along = 6.5;
    let points = [
        (at.0 - sin * along, at.1 - cos * along),
        at,
        (at.0 + sin * along, at.1 + cos * along),
    ];
    println!(
        "the pieces: three on a {slope:.1} degree slope at ({:.0}, {:.0}), heading {yaw:.1} degrees",
        at.0, at.1
    );
    Some((at, points, yaw))
}

/// The generated object of the build to edit: a road piece of a stretch, at least `clear` metres from every place
/// in `taken` — the pieces are far enough apart not to share a stretch — and inside the map by `margin`m. A map as
/// full of roads as this one may leave no piece that far away: the check takes half the distance, then 200 m.
fn generated_piece<'a>(
    generated: &'a Generated,
    map_m: f64,
    margin: f64,
    taken: &[P],
    clear: f64,
) -> (&'a naves_core::objects::PlacedObject, P) {
    let inside: Vec<&naves_core::objects::PlacedObject> = generated
        .objects
        .iter()
        .filter(|object| object.id.is_some() && object.model.contains("roads\\parts"))
        .filter(|object| {
            object.x > margin
                && object.y > margin
                && object.x < map_m - margin
                && object.y < map_m - margin
        })
        .collect();
    for clear in [clear, clear / 2.0, 200.0] {
        if let Some(piece) = inside.iter().find(|object| {
            taken
                .iter()
                .all(|at| (object.x - at.0).hypot(object.y - at.1) > clear)
        }) {
            return (piece, (piece.x, piece.y));
        }
    }
    panic!(
        "no generated road piece of the {} is {clear:.0} m from every place already taken",
        inside.len()
    )
}

/// The bridge span to replace: one of the build's spans with its ways, long enough for a bridge model to be fitted
/// to it and far from `away` (as close as the map allows, see [`generated_piece`]).
fn bridge_span(generated: &Generated, away: P) -> &BuiltSpan {
    for clear in [400.0, 200.0, 50.0] {
        if let Some(span) = generated
            .spans
            .iter()
            .filter(|span| !span.ways.is_empty() && (10.0..=25.0).contains(&span.length))
            .filter(|span| (span.at.0 - away.0).hypot(span.at.1 - away.1) > clear)
            .min_by(|a, b| a.length.total_cmp(&b.length))
        {
            return span;
        }
    }
    panic!("no bridge span of {} to replace", generated.spans.len())
}

/// The object of `generated` with the id `id`, and the height it stands at.
fn object_of<'a>(
    generated: &'a Generated,
    id: &ObjectId,
) -> Option<(&'a naves_core::objects::PlacedObject, f32)> {
    generated
        .objects
        .iter()
        .enumerate()
        .find(|(_, object)| object.id.as_ref() == Some(id))
        .map(|(i, object)| (object, generated.heights[i]))
}

/// The placed model of `generated` that stands within 0.05 m of `at`, with the height it stands at.
fn placed_at<'a>(
    generated: &'a Generated,
    model: &str,
    at: P,
) -> Option<(&'a naves_core::objects::PlacedObject, f32)> {
    generated
        .objects
        .iter()
        .enumerate()
        .find(|(_, object)| {
            object.id.is_none()
                && object.model == model
                && (object.x - at.0).abs() < 0.05
                && (object.y - at.1).abs() < 0.05
        })
        .map(|(i, object)| (object, generated.heights[i]))
}

/// What [`object_edits`] leaves for the wrapper's images and for `naves build`.
pub(crate) struct ObjectCheck {
    /// The build with every edit.
    pub generated: Generated,
    /// Where the three pieces were put.
    pub site: P,
    /// The middle of the replaced bridge span.
    pub span: P,
    /// What `naves build` must put into the world file: the counts, the models, the bridge and the edits.
    pub expected: Value,
}

/// The object edits of the example: an `edits/overrides.toml` of two entries that the first save moves over, three
/// placed road pieces, one moved and one deleted generated piece, a replaced bridge span and one model an agent
/// places through the standalone MCP host — each one edit and one undo step, undone and redone byte for byte.
/// Panics when the project has no piece or span to edit, which the project of a check must have.
/// Adds a stream 2 m wide under the middle of the first bridge way of the extract, so that the build lays a span for
/// it: water keeps a bridge whatever its height, while a bridge with nothing underneath it is plain road.
///
/// # Errors
///
/// The message of the edit that failed.
fn stream_under_a_bridge(
    session: &mut EditSession,
    dir: &Path,
    frame: &naves_core::heightmap::MapGeo,
) -> Result<(), String> {
    let found = session
        .source
        .ways
        .ways
        .iter()
        .find(|way| {
            matches!(
                naves_core::features::classify(&way.tags),
                Some(FeatureKind::Road { bridge: true, .. })
            )
        })
        .and_then(|way| {
            let line: Vec<(f64, f64)> = way
                .points
                .iter()
                .filter_map(|&(lat, lon)| frame.to_map(lat, lon).ok())
                .collect();
            (line.len() >= 2).then_some((way.id, line))
        });
    let Some((id, line)) = found else {
        return Ok(());
    };
    let total: f64 = line
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    if !(total.is_finite() && total > 0.0) {
        return Ok(());
    }
    // the middle of the line and its direction there
    let mut at = 0.0;
    let mut middle = (line[0], line[0]);
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let step = (b.0 - a.0).hypot(b.1 - a.1);
        if at + step >= total / 2.0 {
            let f = ((total / 2.0 - at) / step).clamp(0.0, 1.0);
            middle = (
                (a.0 + f * (b.0 - a.0), a.1 + f * (b.1 - a.1)),
                (b.0 - a.0, b.1 - a.1),
            );
            break;
        }
        at += step;
    }
    let (cross, heading) = middle;
    let length = heading.0.hypot(heading.1);
    if !(length.is_finite() && length > 0.0) {
        return Ok(());
    }
    let (ax, ay) = (-heading.1 / length, heading.0 / length);
    let ends: Vec<(f64, f64)> = [
        (cross.0 - 40.0 * ax, cross.1 - 40.0 * ay),
        (cross.0 + 40.0 * ax, cross.1 + 40.0 * ay),
    ]
    .into_iter()
    .filter_map(|(x, y)| frame.to_geo(x, y).ok())
    .collect();
    session.apply_ways(dir, |edits, _source| {
        let mut nodes = Vec::new();
        for (lat, lon) in &ends {
            nodes.push(edits.new_node(*lat, *lon, By::User)?);
        }
        let mut tags = std::collections::BTreeMap::new();
        tags.insert("waterway".to_string(), "stream".to_string());
        edits.add_way(tags, nodes, By::User)?;
        println!("a stream under the bridge {id}");
        Ok(())
    })
}

pub(crate) fn object_edits(check: &Check<'_>) -> ObjectCheck {
    let dir = check.dir;
    let project = check.project;
    let tools = check.tools;
    let map_m = project.map_size_m();
    let margin = check.tuning.margin_m;

    let source = read_source(dir, project).unwrap();
    let frame = source.frame.clone();
    let mut session = EditSession::new(source);
    session.watch(dir);
    assert!(
        is_empty_edits(dir),
        "the project must start without ways or terrain edits"
    );
    assert!(
        !dir.join("edits/objects.toml").exists(),
        "the project must start without edits/objects.toml"
    );
    assert!(
        !dir.join("edits/overrides.toml").exists(),
        "the check writes the old file itself"
    );
    println!("edits: no ways, no terrain, no objects.toml, no overrides.toml");

    // a stream under the middle of one of the extract's bridges: water keeps a bridge whatever its height (a bridge
    // with nothing underneath it is plain road, see `naves_core::bridgekind::LEVEL_MAX_M`), and this check needs a
    // span of the extract's own bridges to replace
    stream_under_a_bridge(&mut session, dir, &frame).unwrap();
    println!("a stream under a bridge of the extract");

    println!("baseline generation");
    let (base, base_s) = check.generate(Some((*session.source).clone()));
    assert_eq!(base.objects_report.placed, 0, "no model placed yet");
    assert_eq!(
        base.objects_report.replaced_bridges, 0,
        "no bridge replaced yet"
    );
    assert!(base.objects_report.broken.is_empty(), "nothing broken");
    assert!(
        base.objects_report.outside.is_empty(),
        "nothing outside the map"
    );

    let agent = Agent::start(dir, tools);
    let piece = agent.model("asf3_6", "asf3_6.p3d");
    let bridge_model = agent.model("bridge_wood2", "bridge_wood2.p3d");
    let agent_piece = agent.model("asf1_6", "asf1_6.p3d");
    let road_points: Vec<P> = base
        .features
        .iter()
        .flat_map(|feature| feature.points.iter().copied())
        .collect();
    let (site, points, yaw) =
        steep_site(&base.dem, map_m, margin, &road_points, check.tuning.clear_m);
    let (moved, moved_at) = generated_piece(&base, map_m, margin, &[site], 400.0);
    let moved_id = moved.id.clone().unwrap();
    let moved_model = moved.model.clone();
    let moved_yaw = moved.yaw.to_degrees();
    let moved_geo = frame.to_geo(moved_at.0, moved_at.1).unwrap();
    let (deleted, deleted_at) = generated_piece(&base, map_m, margin, &[site, moved_at], 400.0);
    let deleted_id = deleted.id.clone().unwrap();
    let deleted_model = deleted.model.clone();
    let deleted_yaw = deleted.yaw.to_degrees();
    let deleted_geo = frame.to_geo(deleted_at.0, deleted_at.1).unwrap();
    println!(
        "move {moved_id} ({moved_model}) at ({:.0}, {:.0}), delete {deleted_id} ({deleted_model}) at ({:.0}, {:.0})",
        moved_at.0, moved_at.1, deleted_at.0, deleted_at.1
    );
    let span = bridge_span(&base, site).clone();
    println!(
        "replace the span {} ({}, {:.1} m) at ({:.0}, {:.0}) by {bridge_model}",
        span.id, span.kind, span.length, span.at.0, span.at.1
    );
    assert!(!span.ways.is_empty(), "the span has ways to be found by");

    // ---- the old file of the phase before: two moved edits of generated pieces ----
    let (old_first, old_first_at) =
        generated_piece(&base, map_m, margin, &[site, moved_at, deleted_at], 400.0);
    let (old_second, old_second_at) = generated_piece(
        &base,
        map_m,
        margin,
        &[site, moved_at, deleted_at, old_first_at],
        400.0,
    );
    let mut old = Overrides::default();
    for (object, at, dx, dy) in [
        (old_first, old_first_at, 2.0, 1.5),
        (old_second, old_second_at, -1.5, 3.0),
    ] {
        old.edits.push(naves_core::objects::PinnedEdit {
            id: object.id.clone().expect("a generated object"),
            generated_model: object.model.clone(),
            generated_at: at,
            generated_yaw: object.yaw,
            edit: naves_core::objects::Override::Moved {
                x: at.0 + dx,
                y: at.1 + dy,
                yaw: object.yaw + 0.1,
            },
        });
        println!(
            "the old file moves {} ({}) at ({:.0}, {:.0})",
            old.edits.last().unwrap().id,
            object.model,
            at.0,
            at.1
        );
    }
    old.save(dir).unwrap();
    assert_eq!(
        Overrides::load(dir).unwrap().edits.len(),
        2,
        "edits/overrides.toml has the two entries"
    );
    println!(
        "wrote edits/overrides.toml:\n{}",
        std::fs::read_to_string(dir.join("edits/overrides.toml")).unwrap()
    );

    // ---- the GUI steps, each one edit and one undo step ----
    let place = |at: P, yaw_deg: f64| NewModel {
        model: piece.clone(),
        at,
        yaw_deg,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    };
    let object_edit = |object: ObjectId,
                       model: &str,
                       generated_at: P,
                       generated_yaw_deg: f64,
                       action: ObjectAction| NewObjectEdit {
        object,
        generated_model: model.to_string(),
        generated_at,
        generated_yaw_deg,
        edit: action,
        by: By::User,
    };

    let first_piece = session
        .apply(dir, |snapshot, _| {
            snapshot
                .objects
                .add_model(place(frame.to_geo(points[0].0, points[0].1).unwrap(), yaw))
        })
        .unwrap();
    let after_step_one = three_files(dir);
    // the first save of edits/objects.toml moves the entries of the old file over and renames it
    assert!(
        dir.join("edits/overrides.toml.migrated").is_file(),
        "the old file is renamed"
    );
    assert!(
        !dir.join("edits/overrides.toml").exists(),
        "the old file is gone"
    );
    let migrated = Overrides::parse(
        &std::fs::read_to_string(dir.join("edits/overrides.toml.migrated")).unwrap(),
    )
    .unwrap();
    assert_eq!(migrated.edits.len(), 2, "the old file is kept as it was");
    let now = ObjectEdits::load(dir).unwrap();
    assert_eq!(
        now.objects.len(),
        2,
        "the old file's two entries are in objects.toml"
    );
    assert_eq!(now.models.len(), 1, "and the first placed piece");
    println!(
        "the first object edit migrated edits/overrides.toml: {} object edits, {} models",
        now.objects.len(),
        now.models.len()
    );
    // undo of the migrating step takes the piece back but keeps what it moved over
    assert!(session.undo(dir).unwrap());
    let after_migration = three_files(dir);
    print_three_files(dir);
    assert!(session.redo(dir).unwrap());

    // the GUI's Delete of a placed model: the entry and the shapes attached to it. Taking it back leaves the three
    // files as they were
    session
        .apply(dir, |snapshot, _| {
            snapshot.objects.delete(first_piece)?;
            snapshot
                .terrain
                .delete_attached_to(&Attached::Model(first_piece));
            Ok(())
        })
        .unwrap();
    assert!(
        ObjectEdits::load(dir).unwrap().models.is_empty(),
        "the first piece is deleted"
    );
    assert!(session.undo(dir).unwrap());
    assert_eq!(
        three_files(dir),
        after_step_one,
        "undo of the delete gives the three files back byte for byte"
    );
    println!("Delete of a placed model and its undo left the three files as they were");

    session
        .apply(dir, |snapshot, _| {
            snapshot
                .objects
                .add_model(place(frame.to_geo(points[1].0, points[1].1).unwrap(), yaw))
                .map(drop)
        })
        .unwrap();
    session
        .apply(dir, |snapshot, _| {
            snapshot
                .objects
                .add_model(place(frame.to_geo(points[2].0, points[2].1).unwrap(), yaw))
                .map(drop)
        })
        .unwrap();
    session
        .apply(dir, |snapshot, _| {
            snapshot
                .objects
                .set_object_edit(object_edit(
                    moved_id.clone(),
                    &moved_model,
                    moved_geo,
                    moved_yaw,
                    ObjectAction::Moved {
                        at: frame.to_geo(moved_at.0 + 3.0, moved_at.1 + 2.0).unwrap(),
                        yaw_deg: moved_yaw + 10.0,
                    },
                ))
                .map(drop)
        })
        .unwrap();
    session
        .apply(dir, |snapshot, _| {
            snapshot
                .objects
                .set_object_edit(object_edit(
                    deleted_id.clone(),
                    &deleted_model,
                    deleted_geo,
                    deleted_yaw,
                    ObjectAction::Deleted,
                ))
                .map(drop)
        })
        .unwrap();
    let ways: Vec<ElementId> = span
        .ways
        .iter()
        .filter_map(|&raw| ElementId::from_raw(raw))
        .collect();
    session
        .apply(dir, |snapshot, _| {
            snapshot
                .objects
                .set_bridge(NewBridge {
                    at: frame.to_geo(span.at.0, span.at.1).unwrap(),
                    ways: ways.clone(),
                    model: bridge_model.clone(),
                    yaw_deg: None,
                    offset_m: 0.0,
                    earthwork: Earthwork::Fit,
                    by: By::User,
                })
                .map(drop)
        })
        .unwrap();
    let edited = three_files(dir);
    print_three_files(dir);
    let in_file = ObjectEdits::load(dir).unwrap();
    assert_eq!(in_file.models.len(), 3, "three placed pieces");
    assert_eq!(
        in_file.objects.len(),
        2 + 2,
        "the old two and move and delete"
    );
    assert_eq!(in_file.bridges.len(), 1, "one bridge replaced");
    assert_eq!(edited[0], after_migration[0], "no way edit was written");
    assert_eq!(
        edited[1], after_migration[1],
        "no terrain edit was written: the fit shapes are the build's"
    );
    assert_eq!(
        in_file
            .objects
            .iter()
            .filter(|e| matches!(e.edit, ObjectAction::Deleted))
            .count(),
        1
    );

    // ---- undo and redo of every step of the check ----
    for step in (0..6).rev() {
        assert!(session.undo(dir).unwrap(), "step {step} cannot be undone");
    }
    // the stream this check added under a bridge is one step older than these six and stays, so it can still be undone
    assert!(
        session.can_undo(),
        "the stream under the bridge is the one step left"
    );
    let undone = three_files(dir);
    assert_eq!(
        undone[0], after_migration[0],
        "undo of every step gives edits/ways.toml back byte for byte"
    );
    assert_eq!(
        undone[1], after_migration[1],
        "undo of every step gives edits/terrain.toml back byte for byte"
    );
    // `objects.toml` comes back as it was, but for the id counter: an id that was handed out is never given out
    // again, also not after an undo
    let reference =
        ObjectEdits::parse(&String::from_utf8(after_migration[2].clone().unwrap()).unwrap())
            .unwrap();
    let now = ObjectEdits::load(dir).unwrap();
    assert_eq!(now.models, reference.models, "the models are as they were");
    assert_eq!(
        now.objects, reference.objects,
        "the object edits are as they were"
    );
    assert_eq!(
        now.bridges, reference.bridges,
        "the bridges are as they were"
    );
    assert!(
        now.next_id >= reference.next_id,
        "the id counter is {} and was {}",
        now.next_id,
        reference.next_id
    );
    println!(
        "undo of the six steps gave edits/ways.toml and terrain.toml back byte for byte and objects.toml as it was \
         ({} models, {} object edits, {} bridges); the id counter is {} where it was {}",
        now.models.len(),
        now.objects.len(),
        now.bridges.len(),
        now.next_id,
        reference.next_id
    );
    for step in 0..6 {
        assert!(session.redo(dir).unwrap(), "step {step} cannot be redone");
    }
    assert!(!session.can_redo());
    assert_eq!(
        three_files(dir),
        edited,
        "redo of every step gives the three files back byte for byte"
    );
    println!("redo of the six steps gave the three files back byte for byte");

    // ---- the agent places one model through the standalone MCP host ----
    // The standalone host reads the edit files at its first edit and keeps them; the searches above read only the
    // game's models. So it is called once the session's edits are in the files, as an agent working next to a person
    // would be (a standalone edit does not notice a change made outside it, as the roads do not either).
    let agent_at = (site.0 + 24.0, site.1 + 8.0);
    let placed_json = json_of(&agent.call(
        "model_place",
        &json!({
            "model": agent_piece,
            "point": [agent_at.0, agent_at.1],
            "yaw_deg": yaw,
        }),
    ));
    println!("the agent placed: {placed_json}");
    assert_eq!(placed_json["by"], "ai");
    let after_agent = ObjectEdits::load(dir).unwrap();
    assert_eq!(
        after_agent.models.len(),
        4,
        "three pieces and the agent's model"
    );
    assert!(
        after_agent
            .models
            .iter()
            .any(|model| model.by == By::Ai && model.model == agent_piece),
        "the agent's model is in edits/objects.toml"
    );
    print_three_files(dir);

    // ---- the build with every edit ----
    println!("generation with the object edits");
    // as `naves build` reads them: the files, not the session's memory
    let (g, edit_s) = check.generate(None);
    let report = &g.objects_report;
    println!(
        "edited: {edit_s:.0} s, {} models placed, {} bridges replaced, broken {:?}, outside the map {:?}",
        report.placed, report.replaced_bridges, report.broken, report.outside
    );
    assert_eq!(report.placed, 4, "three pieces and the agent's model");
    assert_eq!(report.replaced_bridges, 1, "one bridge replaced");
    assert!(
        report.broken.is_empty(),
        "nothing broken: {:?}",
        report.broken
    );
    assert!(
        report.outside.is_empty(),
        "nothing outside: {:?}",
        report.outside
    );

    // the span's generated objects are gone, the model stands in the middle of the span
    for id in &span.objects {
        assert!(
            !g.objects
                .iter()
                .any(|object| object.id.as_ref() == Some(id)),
            "{id} of the replaced span is still built"
        );
    }
    let (replacement, deck_height) = placed_at(&g, &bridge_model, span.at)
        .unwrap_or_else(|| panic!("no {bridge_model} at the span {}", span.id));
    let built_span = g
        .spans
        .iter()
        .find(|candidate| candidate.id == span.id)
        .expect("the span is still in the build");
    println!(
        "the replacement: {} at ({:.1}, {:.1}), scale {:.3}, height {deck_height:.2} m, the deck at {:.2} m",
        replacement.model, replacement.x, replacement.y, replacement.scale, built_span.deck
    );
    assert!(
        (0.5..=2.0).contains(&replacement.scale),
        "the scale {} is within the range of edits/objects.toml",
        replacement.scale
    );
    // the model's origin sits below its deck: `deck - scale * deck_height` of the catalogue model
    assert!(
        f64::from(deck_height) <= built_span.deck + 0.1
            && built_span.deck - f64::from(deck_height) < 5.0,
        "the replacement stands at the deck: {deck_height:.2} m against {:.2} m",
        built_span.deck
    );
    // the moved piece is where the edit put it, the deleted one is not built, and every entry of the file is
    // the build's: the two the old file moved over, the move and the delete of the session
    let (moved_now, _) = object_of(&g, &moved_id).expect("the moved piece is built");
    assert!(
        (moved_now.x - (moved_at.0 + 3.0)).abs() < 0.01
            && (moved_now.y - (moved_at.1 + 2.0)).abs() < 0.01,
        "the moved piece stands at ({:.2}, {:.2}), not at the edit's place",
        moved_now.x,
        moved_now.y
    );
    assert!(
        object_of(&g, &deleted_id).is_none(),
        "the deleted piece is not built"
    );
    println!(
        "the moved piece {} stands at ({:.1}, {:.1}); {} is not built",
        moved_id, moved_now.x, moved_now.y, deleted_id
    );
    let mut applied = Vec::new();
    for edit in &after_agent.objects {
        let at = match &edit.edit {
            ObjectAction::Moved { at, .. } => frame.to_map(at.0, at.1).unwrap(),
            ObjectAction::Deleted => {
                assert!(
                    object_of(&g, &edit.object).is_none(),
                    "{} was to be taken away but is built",
                    edit.object
                );
                continue;
            }
            ObjectAction::Replaced { .. } => {
                panic!("no replaced object in this check: {}", edit.object)
            }
        };
        let (object, height) =
            object_of(&g, &edit.object).unwrap_or_else(|| panic!("{} is not built", edit.object));
        assert!(
            (object.x - at.0).hypot(object.y - at.1) < 0.01,
            "{} stands at ({:.2}, {:.2}), not at the edit's ({:.2}, {:.2})",
            edit.object,
            object.x,
            object.y,
            at.0,
            at.1
        );
        println!(
            "the edit of {} ({} by {:?}) is applied: ({:.1}, {:.1}), height {height:.2} m",
            edit.object, object.model, edit.by, object.x, object.y
        );
        applied.push(json!({
            "object": edit.object.to_string(),
            "model": object.model,
            "x": object.x,
            "y": object.y,
            "height": height,
        }));
    }
    assert_eq!(
        applied.len(),
        after_agent.objects.len() - 1,
        "every moved entry of edits/objects.toml is in the build"
    );
    // every placed model stands on the ground at its origin, as the game reads it there
    let placed: [(P, &str); 4] = [
        (points[0], piece.as_str()),
        (points[1], piece.as_str()),
        (points[2], piece.as_str()),
        (agent_at, agent_piece.as_str()),
    ];
    let mut models = Vec::new();
    for (at, model) in placed {
        let (object, height) = placed_at(&g, model, at)
            .unwrap_or_else(|| panic!("no {model} placed at ({:.1}, {:.1})", at.0, at.1));
        let ground = g.heightmap.sample_game(at.0, at.1);
        assert!(
            (f64::from(height) - ground).abs() < 0.01,
            "the model at ({:.1}, {:.1}) stands at {height:.2} m, the ground at {ground:.2} m",
            at.0,
            at.1
        );
        println!(
            "placed: {model} at ({:.1}, {:.1}), height {height:.2} m (ground {ground:.2} m)",
            object.x, object.y
        );
        models.push(json!({
            "model": object.model,
            "x": object.x,
            "y": object.y,
            "height": height,
        }));
    }
    // nothing the roads or the edits report is worse than before
    let new_violations: Vec<&str> = g
        .violations
        .iter()
        .filter(|v| {
            matches!(
                v.rule,
                Rule::EditBroken | Rule::EditOutsideMap | Rule::OrphanedEdit
            )
        })
        .map(|v| v.message.as_str())
        .collect();
    assert!(
        new_violations.is_empty(),
        "the build reports broken edits: {new_violations:?}"
    );
    let conflicts_before = base
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadConflict)
        .count();
    let conflicts = g
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RoadConflict)
        .count();
    println!(
        "violations: {} (was {}), road_conflict {conflicts} (was {conflicts_before})",
        g.violations.len(),
        base.violations.len()
    );
    assert!(
        conflicts <= conflicts_before,
        "the object edits added {conflicts} road conflicts to the {conflicts_before} of the baseline"
    );

    // what `naves build` must put into the world file: the check of the world reads this
    let expected = json!({
        "map_m": map_m,
        "counts": {
            "placed": report.placed,
            "bridges_replaced": report.replaced_bridges,
            "broken": report.broken,
            "outside": report.outside,
            "models_in_objects_toml": after_agent.models.len(),
            "object_edits": after_agent.objects.len(),
            "bridges": after_agent.bridges.len(),
        },
        "models": models,
        "bridge": {
            "span": span.id,
            "model": replacement.model,
            "x": replacement.x,
            "y": replacement.y,
            "height": deck_height,
            "scale": replacement.scale,
            "gone": span.objects.iter().map(ToString::to_string).collect::<Vec<_>>(),
        },
        "moved": {
            "object": moved_id.to_string(),
            "x": moved_now.x,
            "y": moved_now.y,
            "height": g.heights[g.objects.iter().position(|o| o.id.as_ref() == Some(&moved_id)).unwrap()],
        },
        "deleted": {
            "object": deleted_id.to_string(),
            "model": deleted_model,
            "x": deleted_at.0,
            "y": deleted_at.1,
            "height": object_of(&base, &deleted_id).expect("the piece to take away").1,
        },
        "object_edits": applied,
        "timing": { "baseline_s": base_s, "edited_s": edit_s },
    });
    println!(
        "timing: baseline generation {base_s:.0} s, with the object edits {edit_s:.0} s \
         ({:.1} % of the baseline)",
        100.0 * edit_s / base_s
    );
    // the edits stay in place: `naves build` makes the world from them
    let left = ObjectEdits::load(dir).unwrap();
    println!(
        "left for `naves build`: {} models, {} object edits, {} bridges",
        left.models.len(),
        left.objects.len(),
        left.bridges.len()
    );
    ObjectCheck {
        generated: g,
        site,
        span: span.at,
        expected,
    }
}

// ---- the images of the Terrain changes layer -----------------------------------------------------------------

/// The Terrain changes layer of `generated` as a PNG `name` in `out`, with the roads when `roads` and the outlines of
/// the edits in `outlines` drawn over it. Returns the file written.
fn write_layer(
    out: &Path,
    name: &str,
    generated: &Generated,
    req: &RenderRequest,
    roads: bool,
    outlines: &[(Vec<P>, [u8; 4], bool)],
) -> PathBuf {
    let data = LayerData {
        heightmap: &generated.heightmap,
        base: Some(&generated.dem),
        features: &generated.features,
        pieces: &generated.pieces,
        objects: &generated.footprints,
    };
    let under = render_topdown(&generated.heightmap, req, None, None).unwrap();
    let mut over = render_layer(MapLayer::TerrainChanges, &data, req).unwrap();
    if roads || !outlines.is_empty() {
        let lines = render_layer(MapLayer::Roads, &data, req).unwrap();
        over = composite(&lines, &over);
    }
    let mut img = composite(&under, &over);
    for (points, colour, closed) in outlines {
        for (i, a) in points.iter().enumerate() {
            let b = if i + 1 < points.len() {
                Some(points[i + 1])
            } else if *closed {
                Some(points[0])
            } else {
                None
            };
            if let Some(b) = b {
                draw_line(&mut img, req, *a, b, *colour);
            }
        }
    }
    img.save(out.join(name)).unwrap();
    println!("wrote {}", out.join(name).display());
    out.join(name)
}

/// A line of `colour` from `a` to `b` in the picture of `req`, two pixels wide.
fn draw_line(img: &mut image::RgbaImage, req: &RenderRequest, a: P, b: P, colour: [u8; 4]) {
    let scale = f64::from(img.width()) / (req.x1 - req.x0);
    let to_px = |p: P| {
        (
            (p.0 - req.x0) * scale,
            f64::from(img.height()) - (p.1 - req.y0) * scale,
        )
    };
    let (pa, pb) = (to_px(a), to_px(b));
    let steps = (pb.0 - pa.0).hypot(pb.1 - pa.1).ceil().max(1.0) as u32;
    for i in 0..=steps {
        let t = f64::from(i) / f64::from(steps);
        let (x, y) = (pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t);
        for dx in 0..2_i64 {
            for dy in 0..2_i64 {
                let (px, py) = (x as i64 + dx, y as i64 + dy);
                if px >= 0
                    && py >= 0
                    && let Some(p) = img.get_pixel_mut_checked(px as u32, py as u32)
                {
                    *p = Rgba(colour);
                }
            }
        }
    }
}

/// The Terrain changes layer of the whole map and of each site of `done`, as PNGs in `out`: the map `map_px` pixels
/// across, a 180 m view of a site `site_px` across, each site once plain and once with the roads and its outlines
/// drawn over the layer. Returns the files written.
pub(crate) fn write_terrain_layers(
    out: &Path,
    map_m: f64,
    done: &TerrainCheck,
    map_px: u32,
    site_px: u32,
) -> Vec<PathBuf> {
    let mut written = vec![write_layer(
        out,
        "terrain-changes-map.png",
        &done.generated,
        &RenderRequest {
            x0: 0.0,
            y0: 0.0,
            x1: map_m,
            y1: map_m,
            px: map_px,
            overlay: Overlay::Hillshade,
        },
        false,
        &[],
    )];
    for (i, (m, _, _)) in done.sites.iter().enumerate() {
        let req = RenderRequest {
            x0: m.0 - 90.0,
            y0: m.1 - 90.0,
            x1: m.0 + 90.0,
            y1: m.1 + 90.0,
            px: site_px,
            overlay: Overlay::Hillshade,
        };
        written.push(write_layer(
            out,
            &format!("site{}-terrain-changes.png", i + 1),
            &done.generated,
            &req,
            false,
            &[],
        ));
        written.push(write_layer(
            out,
            &format!("site{}-outlines.png", i + 1),
            &done.generated,
            &req,
            true,
            &done.outlines,
        ));
    }
    written
}

/// The Terrain changes layer of the whole map, of the three pieces and of the replaced bridge of `done`, as PNGs in
/// `out`, sized as [`write_terrain_layers`] sizes them: the map and a piece view 140 m, a bridge view 120 m across.
pub(crate) fn write_object_layers(
    out: &Path,
    map_m: f64,
    done: &ObjectCheck,
    map_px: u32,
    site_px: u32,
) -> Vec<PathBuf> {
    let view = |at: P, half: f64| RenderRequest {
        x0: at.0 - half,
        y0: at.1 - half,
        x1: at.0 + half,
        y1: at.1 + half,
        px: site_px,
        overlay: Overlay::Hillshade,
    };
    vec![
        write_layer(
            out,
            "object-edits-map-terrain-changes.png",
            &done.generated,
            &RenderRequest {
                x0: 0.0,
                y0: 0.0,
                x1: map_m,
                y1: map_m,
                px: map_px,
                overlay: Overlay::Hillshade,
            },
            false,
            &[],
        ),
        write_layer(
            out,
            "object-edits-pieces-terrain-changes.png",
            &done.generated,
            &view(done.site, 70.0),
            true,
            &[],
        ),
        write_layer(
            out,
            "object-edits-bridge-terrain-changes.png",
            &done.generated,
            &view(done.span, 60.0),
            true,
            &[],
        ),
    ]
}

/// `expected.json` in `out`: what the world check of `naves build` compares the built world against. Returns the file
/// written.
pub(crate) fn write_expected(out: &Path, done: &ObjectCheck) -> PathBuf {
    let path = out.join("expected.json");
    std::fs::write(&path, serde_json::to_string_pretty(&done.expected).unwrap()).unwrap();
    println!("wrote {}", path.display());
    path
}

// ---- the wrappers on the real working example ---------------------------------------------------------------

/// The example's folder from `NAVES_E2E_PROJECT`, and the folder its images go to from `NAVES_E2E_OUT`.
fn example() -> (PathBuf, PathBuf, Project, Tools) {
    let dir = env_path("NAVES_E2E_PROJECT");
    let out = env_path("NAVES_E2E_OUT");
    std::fs::create_dir_all(&out).unwrap();
    let project = Project::load(&dir).unwrap();
    let tools = Tools::locate().unwrap();
    println!("map {} m, scale {:?}", project.map_size_m(), project.scale);
    (dir, out, project, tools)
}

#[test]
#[ignore = "needs the example project"]
fn e2e_terrain_edits() {
    let (dir, out, project, tools) = example();
    assert!(is_empty_edits(&dir), "the project must start without edits");
    let done = terrain_edits(&Check::new(&dir, &project, &tools, EXAMPLE));
    write_terrain_layers(&out, project.map_size_m(), &done, 2048, 1200);
}

#[test]
#[ignore = "needs the example project"]
fn e2e_object_edits() {
    let (dir, out, project, tools) = example();
    let done = object_edits(&Check::new(&dir, &project, &tools, EXAMPLE));
    write_object_layers(&out, project.map_size_m(), &done, 2048, 1200);
    write_expected(&out, &done);
}
