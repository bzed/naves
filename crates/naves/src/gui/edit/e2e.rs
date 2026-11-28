// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The end-to-end check of the terrain edits on the real working example (Berchtesgaden, `terrain_size` 2048).
//! Not run by `make test`: it needs the project, the installed DayZ tools and many minutes.
//!
//! ```text
//! NAVES_E2E_PROJECT=<copy of the project> NAVES_E2E_OUT=<folder for the images> \
//!   cargo test -p naves --release e2e_terrain_edits -- --ignored --nocapture
//! ```
//!
//! It generates the map without edits, draws five edits next to and across real roads (the edits a person would
//! draw with the GUI tools, made through the same [`EditSession`]), generates again, writes the Terrain changes
//! layer and a map with the outlines to `NAVES_E2E_OUT`, and undoes every step.

#![expect(
    clippy::print_stdout,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "a developer check on real data: it fails loudly and reports what it measured"
)]

use std::path::{Path, PathBuf};
use std::time::Instant;

use image::Rgba;
use naves_core::edits::{
    BrushTool, By, Height, NewShape, NewStroke, ShapeKind, Stage, TerrainEdits, WayEdits,
};
use naves_core::features::FeatureKind;
use naves_core::project::Project;
use naves_core::render::{
    LayerData, MapLayer, Overlay, RenderRequest, composite, render_layer, render_topdown,
};
use naves_core::validate::Rule;
use naves_export::generate::{Generated, Stages, generate_from, read_source};
use naves_export::tools::Tools;

use super::EditSession;

type P = (f64, f64);

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")))
}

/// A straight stretch of a drivable road that is far from every other road or path: its middle, its unit
/// direction and the feature id.
fn sites(generated: &Generated, map_m: f64, clear: f64, spacing: f64) -> Vec<(P, P, String)> {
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
            if mid.0 < 800.0 || mid.1 < 800.0 || mid.0 > map_m - 800.0 || mid.1 > map_m - 800.0 {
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

fn generate_timed(
    dir: &Path,
    project: &Project,
    tools: &Tools,
    session: &EditSession,
) -> (Generated, f64) {
    let t = Instant::now();
    let g = generate_from(
        dir,
        project,
        tools,
        Stages::DEFAULT,
        Some((*session.source).clone()),
        &|m| println!("  {m}"),
    )
    .unwrap();
    (g, t.elapsed().as_secs_f64())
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

#[test]
#[ignore = "needs the example project"]
fn e2e_terrain_edits() {
    let dir = env_path("NAVES_E2E_PROJECT");
    let out = env_path("NAVES_E2E_OUT");
    std::fs::create_dir_all(&out).unwrap();
    let project = Project::load(&dir).unwrap();
    let tools = Tools::locate().unwrap();
    let map_m = project.map_size_m();
    println!("map {map_m} m, scale {:?}", project.scale);

    let source = read_source(&dir, &project).unwrap();
    let frame = source.frame.clone();
    let mut session = EditSession::new(source);
    session.watch(&dir);
    assert!(is_empty_edits(&dir), "the project must start without edits");

    println!("baseline generation");
    let (base, base_s) = generate_timed(&dir, &project, &tools, &session);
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
    for (clear, spacing) in [(90.0, 600.0), (60.0, 400.0), (40.0, 300.0), (25.0, 200.0)] {
        sites = self::sites(&base, map_m, clear, spacing);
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
    let rings: Vec<(Vec<P>, [u8; 4], bool)> = vec![
        (pad_beside.ring.clone(), [255, 40, 40, 255], true),
        (pad_across.ring.clone(), [255, 40, 40, 255], true),
        (ditch.line.clone(), [40, 120, 255, 255], false),
        (raise.points.clone(), [255, 220, 0, 255], false),
        (smooth.points.clone(), [0, 230, 120, 255], false),
    ];

    session
        .apply(&dir, |s, _| s.terrain.add_shape(pad_beside).map(drop))
        .unwrap();
    session
        .apply(&dir, |s, _| s.terrain.add_shape(pad_across).map(drop))
        .unwrap();
    session
        .apply(&dir, |s, _| s.terrain.add_shape(ditch).map(drop))
        .unwrap();
    session
        .apply(&dir, |s, _| s.terrain.add_stroke(raise).map(drop))
        .unwrap();
    session
        .apply(&dir, |s, _| s.terrain.add_stroke(smooth).map(drop))
        .unwrap();
    assert!(!is_empty_edits(&dir));
    println!("edits/terrain.toml:\n{}", edit_files(&dir).1);

    println!("generation with five terrain edits");
    let (g, edit_s) = generate_timed(&dir, &project, &tools, &session);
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

    // the layers
    let data = LayerData {
        heightmap: &g.heightmap,
        base: Some(&g.dem),
        features: &g.features,
        pieces: &g.pieces,
    };
    let layer_png = |name: &str, req: &RenderRequest, with_outlines: bool| {
        let under = render_topdown(&g.heightmap, req, None, None).unwrap();
        let mut over = render_layer(MapLayer::TerrainChanges, &data, req).unwrap();
        if with_outlines {
            let roads = render_layer(MapLayer::Roads, &data, req).unwrap();
            over = composite(&roads, &over);
        }
        let mut img = composite(&under, &over);
        if with_outlines {
            for (pts, colour, closed) in &rings {
                let m: Vec<P> = pts
                    .iter()
                    .map(|p| frame.to_map(p.0, p.1).unwrap())
                    .collect();
                for (i, a) in m.iter().enumerate() {
                    let b = if i + 1 < m.len() {
                        Some(m[i + 1])
                    } else if *closed {
                        Some(m[0])
                    } else {
                        None
                    };
                    if let Some(b) = b {
                        draw_line(&mut img, req, *a, b, *colour);
                    }
                }
            }
        }
        img.save(out.join(name)).unwrap();
    };
    let full = RenderRequest {
        x0: 0.0,
        y0: 0.0,
        x1: map_m,
        y1: map_m,
        px: 2048,
        overlay: Overlay::Hillshade,
    };
    layer_png("terrain-changes-map.png", &full, false);
    for (i, (m, _, _)) in sites.iter().enumerate() {
        let req = RenderRequest {
            x0: m.0 - 90.0,
            y0: m.1 - 90.0,
            x1: m.0 + 90.0,
            y1: m.1 + 90.0,
            px: 1200,
            overlay: Overlay::Hillshade,
        };
        layer_png(&format!("site{}-terrain-changes.png", i + 1), &req, false);
        layer_png(&format!("site{}-outlines.png", i + 1), &req, true);
    }

    // undo every step
    for step in (0..5).rev() {
        assert!(session.undo(&dir).unwrap());
        println!(
            "undo, {step} edits left, edits empty: {}",
            is_empty_edits(&dir)
        );
    }
    assert!(
        is_empty_edits(&dir),
        "undo of every step must restore empty edit files"
    );
    let (w, t) = edit_files(&dir);
    println!("after undo, ways.toml:\n{w}\nterrain.toml:\n{t}");
    assert!(!session.undo(&dir).unwrap());
    // redo all, then undo all again
    for _ in 0..5 {
        assert!(session.redo(&dir).unwrap());
    }
    assert!(!is_empty_edits(&dir));
    for _ in 0..5 {
        assert!(session.undo(&dir).unwrap());
    }
    assert!(is_empty_edits(&dir));
    println!("timing: baseline {base_s:.0} s, edited {edit_s:.0} s");
}
