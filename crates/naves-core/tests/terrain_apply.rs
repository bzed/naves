// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Applying terrain strokes and earthwork shapes to a heightmap.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "test code on small synthetic grids; failing loudly is the point"
)]

use naves_core::edits::{
    Attached, BrushTool, By, ElementId, Height, NewShape, NewStroke, ShapeKind, Stage,
    TerrainEdits, TerrainIssue, TerrainReport, apply_terrain_edits,
};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::project::{Project, Scale};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

const SIZE: u32 = 65;
const CELL: f32 = 4.0;

fn project() -> Project {
    let mut p = Project::new("t", 47.585, 12.965, 256.0);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p
}

fn frame() -> MapGeo {
    MapGeo::new(&project()).unwrap()
}

fn scale() -> Scale {
    Scale {
        horizontal: 1.0,
        height: 1.0,
    }
}

fn flat(h: f32) -> Heightmap {
    Heightmap {
        size: SIZE,
        cell_m: CELL,
        h: vec![h; (SIZE * SIZE) as usize],
    }
}

fn idx(col: u32, row: u32) -> usize {
    (row * SIZE + col) as usize
}

/// The vertex at map metres (x, y), which must be on the grid.
fn vx(m: &Heightmap, x: f64, y: f64) -> f32 {
    m.h[idx((x / 4.0) as u32, (y / 4.0) as u32)]
}

fn geo(x: f64, y: f64) -> (f64, f64) {
    frame().to_geo(x, y).unwrap()
}

fn geos(p: &[(f64, f64)]) -> Vec<(f64, f64)> {
    p.iter().map(|&(x, y)| geo(x, y)).collect()
}

fn stroke(tool: BrushTool, pts: &[(f64, f64)], radius: f64, strength: f64) -> NewStroke {
    NewStroke {
        tool,
        points: geos(pts),
        radius_m: radius,
        strength,
        stage: Stage::Ground,
        by: By::User,
    }
}

fn shape(kind: ShapeKind) -> NewShape {
    NewShape {
        kind,
        ring: Vec::new(),
        line: Vec::new(),
        width_m: None,
        target: None,
        from: None,
        to: None,
        height_m: None,
        blend_m: 20.0,
        stage: Stage::Ground,
        attached: None,
        by: By::User,
    }
}

/// A square area of the kind around (128, 128), half a side of 30 m.
fn area(kind: ShapeKind, target: Option<Height>, height_m: Option<f64>) -> NewShape {
    let mut s = shape(kind);
    s.ring = geos(&[(98.0, 98.0), (158.0, 98.0), (158.0, 158.0), (98.0, 158.0)]);
    s.target = target;
    s.height_m = height_m;
    s
}

fn run_stage(
    heights: &mut Heightmap,
    dem: &Heightmap,
    edits: &TerrainEdits,
    stage: Stage,
) -> (TerrainReport, Vec<bool>) {
    apply_terrain_edits(heights, dem, edits, stage, &frame(), &scale(), &|_| true)
}

fn run(heights: &mut Heightmap, edits: &TerrainEdits) -> (TerrainReport, Vec<bool>) {
    let dem = flat(100.0);
    run_stage(heights, &dem, edits, Stage::Ground)
}

fn one_stroke(s: NewStroke) -> TerrainEdits {
    let mut e = TerrainEdits::default();
    e.add_stroke(s).unwrap();
    e
}

fn one_shape(s: NewShape) -> TerrainEdits {
    let mut e = TerrainEdits::default();
    e.add_shape(s).unwrap();
    e
}

fn near(a: f32, b: f32, eps: f32) {
    assert!((a - b).abs() <= eps, "{a} is not {b} +- {eps}");
}

#[test]
fn raise_lifts_the_centre_by_strength() {
    let mut m = flat(100.0);
    let (report, _) = run(
        &mut m,
        &one_stroke(stroke(BrushTool::Raise, &[(128.0, 128.0)], 20.0, 2.0)),
    );
    assert_eq!(report.applied, 1);
    near(vx(&m, 128.0, 128.0), 102.0, 1e-3);
    near(vx(&m, 148.0, 128.0), 100.0, 1e-4);
    near(
        vx(&m, 140.0, 128.0),
        100.0 + 2.0 * falloff(12.0 / 20.0),
        1e-3,
    );
    near(vx(&m, 100.0, 100.0), 100.0, 1e-6);
}

fn falloff(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (1.0 - (3.0 * t * t - 2.0 * t * t * t)) as f32
}

#[test]
fn raise_at_half_radius_is_half() {
    // 10 m is on the grid for a 40 m radius around x = 120 (30 m = 7.5 cells is not; 20 m = 5 cells is)
    let mut m = flat(100.0);
    run(
        &mut m,
        &one_stroke(stroke(BrushTool::Raise, &[(128.0, 128.0)], 40.0, 2.0)),
    );
    near(vx(&m, 148.0, 128.0), 101.0, 1e-3);
}

#[test]
fn a_long_stroke_does_not_pile_up() {
    let pts: Vec<(f64, f64)> = (0..50)
        .map(|i| (40.0 + f64::from(i) * 3.0, 128.0))
        .collect();
    let mut m = flat(100.0);
    run(
        &mut m,
        &one_stroke(stroke(BrushTool::Raise, &pts, 12.0, 1.0)),
    );
    let top = m.h.iter().copied().fold(f32::MIN, f32::max);
    assert!(top <= 101.0 + 1e-4, "{top}");
    assert!(top > 100.9);
}

#[test]
fn lower_is_raise_inverted() {
    let mut up = flat(100.0);
    let mut down = flat(100.0);
    let pts = [(100.0, 120.0), (150.0, 130.0)];
    run(
        &mut up,
        &one_stroke(stroke(BrushTool::Raise, &pts, 15.0, 1.5)),
    );
    run(
        &mut down,
        &one_stroke(stroke(BrushTool::Lower, &pts, 15.0, 1.5)),
    );
    for (a, b) in up.h.iter().zip(&down.h) {
        near(a - 100.0, 100.0 - b, 1e-5);
    }
}

#[test]
fn smooth_removes_a_spike() {
    let mut m = flat(100.0);
    m.h[idx(32, 32)] += 10.0;
    run(
        &mut m,
        &one_stroke(stroke(BrushTool::Smooth, &[(128.0, 128.0)], 20.0, 1.0)),
    );
    assert!(m.h[idx(32, 32)] < 103.0, "{}", m.h[idx(32, 32)]);
}

#[test]
fn flatten_pulls_to_the_first_point() {
    let mut m = flat(100.0);
    for row in 0..SIZE {
        for col in 0..SIZE {
            m.h[idx(col, row)] = 100.0 + col as f32;
        }
    }
    // first point at x = 100 (height 125), the path runs east
    run(
        &mut m,
        &one_stroke(stroke(
            BrushTool::Flatten,
            &[(100.0, 128.0), (160.0, 128.0)],
            10.0,
            1.0,
        )),
    );
    near(vx(&m, 100.0, 128.0), 125.0, 1e-3);
    near(vx(&m, 160.0, 128.0), 125.0, 1e-3);
    near(vx(&m, 20.0, 128.0), 105.0, 1e-6);
}

#[test]
fn a_pad_is_flat_at_its_target() {
    let mut m = flat(100.0);
    let e = one_shape(area(ShapeKind::Pad, Some(Height::Offset(3.0)), None));
    let (report, _) = run(&mut m, &e);
    assert_eq!(report.applied, 1);
    for (x, y) in [(100.0, 100.0), (128.0, 128.0), (156.0, 156.0)] {
        near(vx(&m, x, y), 103.0, 1e-4);
    }
    // 10 m outside the edge, blend 20 m: f(0.5) = 0.5
    near(vx(&m, 168.0, 128.0), 101.5, 1e-3);
    near(vx(&m, 180.0, 128.0), 100.0, 1e-5);
    near(vx(&m, 20.0, 20.0), 100.0, 0.0);
}

fn ground(f: impl Fn(u32, u32) -> f32) -> Heightmap {
    let mut m = flat(0.0);
    for row in 0..SIZE {
        for col in 0..SIZE {
            m.h[idx(col, row)] = f(col, row);
        }
    }
    m
}

#[test]
fn cut_only_lowers_and_fill_only_raises() {
    // a 45 degree ramp: height = x (map metres) around 128: 98 .. 158
    let base = ground(|col, _| col as f32 * 4.0);
    let dem = base.clone();
    let mut cut = base.clone();
    let e = one_shape(area(ShapeKind::Cut, Some(Height::Level(128.0)), None));
    run_stage(&mut cut, &dem, &e, Stage::Ground);
    let mut fill = base.clone();
    let e = one_shape(area(ShapeKind::Fill, Some(Height::Level(128.0)), None));
    run_stage(&mut fill, &dem, &e, Stage::Ground);
    for row in 25..40 {
        for col in 25..40 {
            let b = base.h[idx(col, row)];
            assert!(cut.h[idx(col, row)] <= b + 1e-5);
            assert!(fill.h[idx(col, row)] >= b - 1e-5);
        }
    }
    near(vx(&cut, 150.0, 128.0), 128.0, 1e-3);
    near(vx(&cut, 104.0, 128.0), 104.0, 1e-3);
    near(vx(&fill, 104.0, 128.0), 128.0, 1e-3);
    near(vx(&fill, 152.0, 128.0), 152.0, 1e-3);
}

#[test]
fn a_mound_follows_the_ground() {
    let base = ground(|col, _| col as f32 * 2.0);
    let mut m = base.clone();
    let e = one_shape(area(ShapeKind::Mound, None, Some(5.0)));
    run_stage(&mut m, &base.clone(), &e, Stage::Ground);
    for (x, y) in [(110.0, 128.0), (128.0, 128.0), (150.0, 140.0)] {
        near(vx(&m, x, y) - vx(&base, x, y), 5.0, 1e-4);
    }
    let mut p = base.clone();
    let e = one_shape(area(ShapeKind::Pit, None, Some(5.0)));
    run_stage(&mut p, &base, &e, Stage::Ground);
    near(vx(&base, 128.0, 128.0) - vx(&p, 128.0, 128.0), 5.0, 1e-4);
}

fn line(kind: ShapeKind, pts: &[(f64, f64)], width: f64) -> NewShape {
    let mut s = shape(kind);
    s.line = geos(pts);
    s.width_m = Some(width);
    s
}

#[test]
fn a_ramp_runs_from_one_height_to_the_other() {
    let mut m = flat(100.0);
    let mut s = line(ShapeKind::Ramp, &[(96.0, 128.0), (160.0, 128.0)], 12.0);
    s.from = Some(Height::Offset(0.0));
    s.to = Some(Height::Offset(6.0));
    run(&mut m, &one_shape(s));
    near(vx(&m, 128.0, 128.0), 103.0, 0.05);
    near(vx(&m, 96.0, 128.0), 100.0, 0.05);
    near(vx(&m, 160.0, 128.0), 106.0, 0.05);
}

#[test]
fn a_ditch_is_lower_by_its_depth() {
    let mut m = flat(100.0);
    let mut s = line(ShapeKind::Ditch, &[(60.0, 128.0), (200.0, 128.0)], 8.0);
    s.height_m = Some(2.0);
    run(&mut m, &one_shape(s));
    near(vx(&m, 128.0, 128.0), 98.0, 1e-4);
    near(vx(&m, 128.0, 180.0), 100.0, 1e-4);
    let mut m = flat(100.0);
    let mut s = line(ShapeKind::Embankment, &[(60.0, 128.0), (200.0, 128.0)], 8.0);
    s.height_m = Some(2.0);
    run(&mut m, &one_shape(s));
    near(vx(&m, 128.0, 128.0), 102.0, 1e-4);
}

#[test]
fn a_terrace_is_one_height_along_its_line() {
    let base = ground(|_, row| 100.0 + row as f32 * 0.5);
    let mut m = base.clone();
    let mut s = line(ShapeKind::Terrace, &[(60.0, 128.0), (200.0, 128.0)], 12.0);
    s.target = Some(Height::Offset(0.0));
    run_stage(&mut m, &base.clone(), &one_shape(s), Stage::Ground);
    let reference = vx(&base, 60.0, 128.0);
    for x in [60.0, 100.0, 128.0, 160.0, 200.0] {
        near(vx(&m, x, 128.0), reference, 1e-4);
        near(vx(&m, x, 132.0), reference, 1e-4);
    }
}

#[test]
fn a_bow_tie_ring_fills_even_odd() {
    let mut s = shape(ShapeKind::Pad);
    s.ring = geos(&[
        (100.0, 100.0),
        (156.0, 156.0),
        (156.0, 100.0),
        (100.0, 156.0),
    ]);
    s.target = Some(Height::Offset(4.0));
    s.blend_m = 0.0;
    let mut m = flat(100.0);
    run(&mut m, &one_shape(s));
    // the two lobes (left and right of the crossing) are inside, top and bottom are not
    near(vx(&m, 108.0, 128.0), 104.0, 1e-4);
    near(vx(&m, 148.0, 128.0), 104.0, 1e-4);
    near(vx(&m, 128.0, 108.0), 100.0, 1e-4);
    near(vx(&m, 128.0, 148.0), 100.0, 1e-4);
}

#[test]
fn a_collinear_ring_changes_nothing() {
    let mut s = shape(ShapeKind::Pad);
    s.ring = geos(&[(100.0, 128.0), (128.0, 128.0), (156.0, 128.0)]);
    s.target = Some(Height::Offset(4.0));
    let mut m = flat(100.0);
    let (report, mask) = run(&mut m, &one_shape(s));
    assert_eq!(m, flat(100.0));
    assert!(mask.iter().all(|&b| !b));
    assert_eq!(report.applied, 0);
}

#[test]
fn an_offset_follows_the_dem() {
    for dem_h in [100.0_f32, 250.0] {
        let mut m = flat(dem_h);
        let dem = flat(dem_h);
        let e = one_shape(area(ShapeKind::Pad, Some(Height::Offset(3.0)), None));
        run_stage(&mut m, &dem, &e, Stage::Ground);
        near(vx(&m, 128.0, 128.0), dem_h + 3.0, 1e-4);
    }
    // a Level is above sea level whatever the DEM says
    let mut m = flat(250.0);
    let e = one_shape(area(ShapeKind::Pad, Some(Height::Level(120.0)), None));
    run_stage(&mut m, &flat(250.0), &e, Stage::Ground);
    near(vx(&m, 128.0, 128.0), 120.0, 1e-4);
}

#[test]
fn an_offset_is_relative_to_the_dem_not_the_edited_ground() {
    let mut m = flat(180.0);
    let e = one_shape(area(ShapeKind::Pad, Some(Height::Offset(3.0)), None));
    run_stage(&mut m, &flat(100.0), &e, Stage::Ground);
    near(vx(&m, 128.0, 128.0), 103.0, 1e-4);
}

#[test]
fn sizes_and_heights_follow_the_scale() {
    let mut p = project();
    p.scale.horizontal = 0.5;
    p.scale.height = 2.0;
    p.area.real_extent_m = 512.0; // map size 256 again
    let frame = MapGeo::new(&p).unwrap();
    let sc = Scale {
        horizontal: 0.5,
        height: 2.0,
    };
    let at = |x: f64, y: f64| frame.to_geo(x, y).unwrap();
    let e = one_stroke(NewStroke {
        tool: BrushTool::Raise,
        points: vec![at(128.0, 128.0)],
        radius_m: 20.0,
        strength: 2.0,
        stage: Stage::Ground,
        by: By::User,
    });
    let mut m = flat(100.0);
    apply_terrain_edits(
        &mut m,
        &flat(100.0),
        &e,
        Stage::Ground,
        &frame,
        &sc,
        &|_| true,
    );
    near(vx(&m, 128.0, 128.0), 104.0, 1e-3);
    // 20 m real = 10 map metres: 12 m away is outside, 8 m away is inside
    near(vx(&m, 140.0, 128.0), 100.0, 1e-5);
    assert!(vx(&m, 136.0, 128.0) > 100.0);
}

#[test]
fn the_stages_are_separate() {
    let mut s = area(ShapeKind::Pad, Some(Height::Offset(3.0)), None);
    s.stage = Stage::Finish;
    let e = one_shape(s);
    let mut m = flat(100.0);
    let (report, mask) = run_stage(&mut m, &flat(100.0), &e, Stage::Ground);
    assert_eq!(m, flat(100.0));
    assert_eq!(report.applied, 0);
    assert!(mask.iter().all(|&b| !b));
    let (report, mask) = run_stage(&mut m, &flat(100.0), &e, Stage::Finish);
    assert_eq!(report.applied, 1);
    near(vx(&m, 128.0, 128.0), 103.0, 1e-4);
    assert!(mask.iter().all(|&b| !b), "Finish holds nothing");
}

#[test]
fn the_held_mask_is_the_core_of_ground_shapes() {
    let mut e = TerrainEdits::default();
    let mut s = area(ShapeKind::Pad, Some(Height::Offset(3.0)), None);
    s.blend_m = 20.0;
    e.add_shape(s).unwrap();
    e.add_stroke(stroke(BrushTool::Raise, &[(20.0, 20.0)], 12.0, 1.0))
        .unwrap();
    let mut m = flat(100.0);
    let (_, mask) = run(&mut m, &e);
    assert_eq!(mask.len(), (SIZE * SIZE) as usize);
    assert!(mask[idx(32, 32)]);
    assert!(mask[idx(26, 26)]);
    assert!(!mask[idx(40, 32)]); // in the band, x = 160 is outside the 158 edge
    assert!(!mask[idx(5, 5)]); // the stroke
    assert!(!mask[idx(0, 0)]);
}

#[test]
fn an_edit_off_the_map_is_outside() {
    let mut s = area(ShapeKind::Pad, Some(Height::Offset(3.0)), None);
    s.ring = geos(&[(600.0, 600.0), (650.0, 600.0), (650.0, 650.0)]);
    let mut e = one_shape(s);
    let far = stroke(BrushTool::Raise, &[(-500.0, -500.0)], 10.0, 1.0);
    e.add_stroke(far).unwrap();
    let mut m = flat(100.0);
    let (report, _) = run(&mut m, &e);
    assert_eq!(m, flat(100.0));
    assert_eq!(report.applied, 0);
    assert_eq!(report.issues.len(), 2);
    assert_eq!(report.issues[0].0, TerrainIssue::Outside { id: 1 });
    assert_eq!(report.issues[0].1, geo(600.0, 600.0));
    assert_eq!(report.issues[1].0, TerrainIssue::Outside { id: 2 });
}

#[test]
fn a_shape_of_a_gone_way_is_detached() {
    let way = ElementId::Osm(4711);
    let mut s = area(ShapeKind::Pad, Some(Height::Offset(3.0)), None);
    s.attached = Some(Attached::Way(way));
    let e = one_shape(s);
    let mut m = flat(100.0);
    let (report, _) = apply_terrain_edits(
        &mut m,
        &flat(100.0),
        &e,
        Stage::Ground,
        &frame(),
        &scale(),
        &|_| false,
    );
    assert_eq!(m, flat(100.0));
    assert_eq!(report.applied, 0);
    assert_eq!(report.issues[0].0, TerrainIssue::Detached { id: 1, way });
    // the way exists: applied
    let (report, _) = apply_terrain_edits(
        &mut m,
        &flat(100.0),
        &e,
        Stage::Ground,
        &frame(),
        &scale(),
        &|w| w == way,
    );
    assert_eq!(report.applied, 1);
    assert_eq!(report.issues, Vec::new());
}

#[test]
fn the_order_is_the_id_order() {
    let pad = area(ShapeKind::Pad, Some(Height::Offset(3.0)), None);
    let raise = stroke(BrushTool::Raise, &[(128.0, 128.0)], 20.0, 2.0);
    // raise (id 1) then pad (id 2): the pad wins
    let mut a = TerrainEdits::default();
    a.add_stroke(raise.clone()).unwrap();
    a.add_shape(pad.clone()).unwrap();
    // pad (id 1) then raise (id 2): the pad is raised
    let mut b = TerrainEdits::default();
    b.add_shape(pad.clone()).unwrap();
    b.add_stroke(raise.clone()).unwrap();
    let (mut ma, mut mb) = (flat(100.0), flat(100.0));
    run(&mut ma, &a);
    run(&mut mb, &b);
    assert_ne!(ma, mb);
    near(vx(&ma, 128.0, 128.0), 103.0, 1e-4);
    near(vx(&mb, 128.0, 128.0), 105.0, 1e-4);
    // each equals applying the edits one by one
    let mut one = flat(100.0);
    run(&mut one, &one_stroke(raise));
    run(&mut one, &one_shape(pad));
    assert_eq!(ma, one);
}

proptest! {
    #![proptest_config(Config {
        cases: 256,
        rng_seed: RngSeed::Fixed(0x54_45_52),
        ..Config::default()
    })]

    #[test]
    fn apply_never_panics_and_stays_finite(
        base in prop::collection::vec(-500.0_f32..3000.0, 25),
        strokes in prop::collection::vec(
            (0_u8..4, prop::collection::vec((-60.0_f64..320.0, -60.0_f64..320.0), 1..6), 0.5_f64..120.0, 0.01_f64..1.0, any::<bool>()),
            0..5,
        ),
        shapes in prop::collection::vec(
            (0_u8..9, prop::collection::vec((-60.0_f64..320.0, -60.0_f64..320.0), 2..7), 0.5_f64..60.0, 0.0_f64..40.0, -50.0_f64..50.0, 0.0_f64..30.0, any::<bool>()),
            0..5,
        ),
    ) {
        let mut m = flat(0.0);
        for (i, v) in m.h.iter_mut().enumerate() {
            *v = base[i % base.len()];
        }
        let dem = m.clone();
        let mut e = TerrainEdits::default();
        for (tool, pts, r, strength, finish) in strokes {
            let tool = [BrushTool::Raise, BrushTool::Lower, BrushTool::Smooth, BrushTool::Flatten][usize::from(tool)];
            let mut s = stroke(tool, &pts, r, strength);
            if matches!(tool, BrushTool::Raise | BrushTool::Lower) {
                s.strength = 1.0 + strength * 10.0;
            }
            s.stage = if finish { Stage::Finish } else { Stage::Ground };
            let _ = e.add_stroke(s);
        }
        for (kind, pts, width, blend, level, height, level_kind) in shapes {
            let kind = [
                ShapeKind::Pad, ShapeKind::Cut, ShapeKind::Fill, ShapeKind::Mound, ShapeKind::Pit,
                ShapeKind::Ramp, ShapeKind::Ditch, ShapeKind::Embankment, ShapeKind::Terrace,
            ][usize::from(kind)];
            let h = if level_kind { Height::Level(level + 100.0) } else { Height::Offset(level) };
            let mut s = if kind.is_area() {
                let mut s = shape(kind);
                s.ring = geos(&pts);
                s
            } else {
                line(kind, &pts, width)
            };
            s.blend_m = blend;
            match kind {
                ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill | ShapeKind::Terrace => s.target = Some(h),
                ShapeKind::Ramp => { s.from = Some(h); s.to = Some(Height::Offset(height)); }
                _ => s.height_m = Some(height),
            }
            let _ = e.add_shape(s);
        }
        for stage in [Stage::Ground, Stage::Finish] {
            let (_, mask) = run_stage(&mut m, &dem, &e, stage);
            prop_assert_eq!(mask.len(), m.h.len());
        }
        prop_assert!(m.h.iter().all(|v| v.is_finite()));
    }
}
