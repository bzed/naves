// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `edits/terrain.toml`: brush strokes and earthwork shapes.

use naves_core::edits::{
    Attached, BrushTool, By, EditsError, ElementId, Height, MAX_SHAPE_POINTS, NewShape, NewStroke,
    Shape, ShapeKind, Stage, Stroke, TerrainEdits,
};

fn pts(n: usize) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            #[expect(clippy::cast_precision_loss, reason = "small test index")]
            let f = i as f64;
            (47.5 + f * 0.0001, 12.9 + (f * f) * 0.00001)
        })
        .collect()
}

fn stroke(tool: BrushTool, strength: f64) -> NewStroke {
    NewStroke {
        tool,
        points: pts(3),
        radius_m: 12.0,
        strength,
        stage: Stage::Ground,
        by: By::User,
    }
}

fn shape(kind: ShapeKind) -> NewShape {
    let mut s = NewShape {
        kind,
        ring: Vec::new(),
        line: Vec::new(),
        width_m: None,
        target: None,
        from: None,
        to: None,
        height_m: None,
        blend_m: 10.0,
        stage: Stage::Finish,
        attached: None,
        by: By::Ai,
    };
    if kind.is_area() {
        s.ring = pts(4);
    } else {
        s.line = pts(3);
        s.width_m = Some(6.0);
    }
    match kind {
        ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill => s.target = Some(Height::Level(612.0)),
        ShapeKind::Terrace => s.target = Some(Height::Offset(-1.5)),
        ShapeKind::Mound | ShapeKind::Pit | ShapeKind::Ditch | ShapeKind::Embankment => {
            s.height_m = Some(2.0);
        }
        ShapeKind::Ramp => {
            s.from = Some(Height::Offset(0.0));
            s.to = Some(Height::Level(640.0));
        }
    }
    s
}

const KINDS: [ShapeKind; 9] = [
    ShapeKind::Pad,
    ShapeKind::Cut,
    ShapeKind::Fill,
    ShapeKind::Mound,
    ShapeKind::Pit,
    ShapeKind::Ramp,
    ShapeKind::Ditch,
    ShapeKind::Embankment,
    ShapeKind::Terrace,
];

fn invalid_what(r: Result<impl std::fmt::Debug, EditsError>) -> String {
    match r {
        Err(EditsError::Invalid { what, .. }) => what,
        Err(other) => format!("not Invalid: {other}"),
        Ok(value) => format!("no error: {value:?}"),
    }
}

#[test]
fn a_terrain_file_round_trips() {
    let mut edits = TerrainEdits::default();
    for (tool, strength) in [
        (BrushTool::Raise, 2.0),
        (BrushTool::Lower, 1.5),
        (BrushTool::Smooth, 0.5),
        (BrushTool::Flatten, 1.0),
    ] {
        edits.add_stroke(stroke(tool, strength)).unwrap();
    }
    for kind in KINDS {
        edits.add_shape(shape(kind)).unwrap();
    }
    let mut attached = shape(ShapeKind::Ditch);
    attached.attached = Some(Attached::Way(ElementId::User(3)));
    edits.add_shape(attached).unwrap();

    let dir = tempfile::tempdir().unwrap();
    edits.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("edits/terrain.toml")).unwrap();
    assert!(
        text.contains("[[stroke]]") && text.contains("[[shape]]"),
        "{text}"
    );
    assert_eq!(TerrainEdits::load(dir.path()).unwrap(), edits);
}

#[test]
fn a_missing_file_is_no_edits() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        TerrainEdits::load(dir.path()).unwrap(),
        TerrainEdits::default()
    );
}

#[test]
fn heights_read_as_offset_and_level_tables() {
    let text = r#"
format = 1
next_id = 3

[[shape]]
id = 1
kind = "ramp"
line = [[47.5, 12.9], [47.51, 12.9]]
width_m = 5.0
from = { offset = 1.5 }
to = { level = 612.0 }
attached = { way = "u3" }
"#;
    let edits = TerrainEdits::parse(text).unwrap();
    let s = &edits.shapes[0];
    assert_eq!(s.from, Some(Height::Offset(1.5)));
    assert_eq!(s.to, Some(Height::Level(612.0)));
    assert_eq!(s.attached, Some(Attached::Way(ElementId::User(3))));
    assert_eq!(s.blend_m.to_bits(), 10.0_f64.to_bits());
    assert_eq!(s.stage, Stage::Ground);
}

#[test]
fn a_ring_needs_three_distinct_points() {
    let mut edits = TerrainEdits::default();
    let mut two = shape(ShapeKind::Pad);
    two.ring = pts(2);
    assert!(edits.add_shape(two).is_err());
    let mut dup = shape(ShapeKind::Pad);
    dup.ring = vec![(47.5, 12.9), (47.6, 12.9), (47.5, 12.9)];
    assert!(edits.add_shape(dup).is_err());
    assert_eq!(edits, TerrainEdits::default());

    let text = "format = 1\nnext_id = 2\n[[shape]]\nid = 1\nkind = \"pad\"\nring = [[47.5, 12.9], [47.6, 12.9]]\ntarget = { level = 600.0 }\n";
    assert!(matches!(
        TerrainEdits::parse(text),
        Err(EditsError::Invalid { .. })
    ));
}

#[test]
fn each_kind_needs_its_fields() {
    let mut cases: Vec<NewShape> = Vec::new();
    let mut ramp = shape(ShapeKind::Ramp);
    ramp.from = None;
    cases.push(ramp);
    let mut pad = shape(ShapeKind::Pad);
    pad.line = pts(3);
    cases.push(pad);
    let mut ditch = shape(ShapeKind::Ditch);
    ditch.width_m = None;
    cases.push(ditch);
    let mut mound = shape(ShapeKind::Mound);
    mound.target = Some(Height::Level(1.0));
    cases.push(mound);
    for case in cases {
        let kind = case.kind;
        // Through the file, so the shape's id shows in `what`.
        let mut edits = TerrainEdits {
            next_id: 8,
            ..TerrainEdits::default()
        };
        edits.shapes.push(Shape::from_new(7, case.clone()));
        assert_eq!(
            invalid_what(edits.validate().map(|()| 0)),
            "shape 7",
            "{kind:?}"
        );
        assert!(TerrainEdits::default().add_shape(case).is_err(), "{kind:?}");
    }
}

#[test]
fn limits_are_enforced() {
    let mut edits = TerrainEdits::default();
    let mut s = stroke(BrushTool::Raise, 1.0);
    s.radius_m = 501.0;
    assert!(edits.add_stroke(s).is_err());
    let mut s = stroke(BrushTool::Raise, 51.0);
    assert!(edits.add_stroke(s.clone()).is_err());
    s.strength = 1.0;
    s.tool = BrushTool::Smooth;
    s.strength = 1.5;
    assert!(edits.add_stroke(s).is_err());
    let mut s = stroke(BrushTool::Raise, 1.0);
    s.points[1].0 = f64::NAN;
    assert!(edits.add_stroke(s).is_err());

    let mut big = shape(ShapeKind::Pad);
    big.ring = pts(MAX_SHAPE_POINTS + 1);
    assert!(edits.add_shape(big).is_err());
    let mut wide = shape(ShapeKind::Ditch);
    wide.width_m = Some(201.0);
    assert!(edits.add_shape(wide).is_err());
    let mut blend = shape(ShapeKind::Pad);
    blend.blend_m = 201.0;
    assert!(edits.add_shape(blend).is_err());
    let mut high = shape(ShapeKind::Pad);
    high.target = Some(Height::Level(9001.0));
    assert!(edits.add_shape(high).is_err());
    let mut off = shape(ShapeKind::Pad);
    off.target = Some(Height::Offset(500.5));
    assert!(edits.add_shape(off).is_err());
    let mut lat = shape(ShapeKind::Pad);
    lat.ring[0].0 = 91.0;
    assert!(edits.add_shape(lat).is_err());
    assert_eq!(edits, TerrainEdits::default());

    let text = "format = 1\nnext_id = 1\n[[stroke]]\nid = 1\ntool = \"raise\"\npoints = [[47.5, 12.9]]\nradius_m = 5.0\nstrength = 1.0\n";
    assert!(matches!(
        TerrainEdits::parse(text),
        Err(EditsError::Invalid { .. })
    ));
    let text = text.replace("next_id = 1", "next_id = 2");
    assert!(TerrainEdits::parse(&text).is_ok());
    let nan = text.replace("12.9]]", "nan]]");
    assert!(TerrainEdits::parse(&nan).is_err());
    let dup = format!(
        "{text}\n[[stroke]]\nid = 1\ntool = \"raise\"\npoints = [[47.5, 12.9]]\nradius_m = 5.0\nstrength = 1.0\n"
    );
    assert!(TerrainEdits::parse(&dup).is_err());
    assert!(TerrainEdits::parse(&format!("{text}bogus = 1\n")).is_err());
}

#[test]
fn ops_leave_the_set_unchanged_on_error() {
    let mut edits = TerrainEdits::default();
    let id = edits.add_shape(shape(ShapeKind::Mound)).unwrap();
    let before = edits.clone();
    let mut bad = shape(ShapeKind::Pad);
    bad.ring = pts(2);
    assert!(edits.add_shape(bad.clone()).is_err());
    assert!(edits.replace_shape(id, bad).is_err());
    assert!(edits.replace_shape(99, shape(ShapeKind::Pad)).is_err());
    assert!(edits.delete(99).is_err());
    assert_eq!(edits, before);

    edits.replace_shape(id, shape(ShapeKind::Pad)).unwrap();
    assert_eq!(edits.shapes.len(), 1);
    assert_eq!(edits.shapes[0].id, id);
    assert_eq!(edits.shapes[0].kind, ShapeKind::Pad);
}

#[test]
fn delete_removes_a_stroke_or_a_shape() {
    let mut edits = TerrainEdits::default();
    let a = edits.add_stroke(stroke(BrushTool::Raise, 1.0)).unwrap();
    let b = edits.add_shape(shape(ShapeKind::Pad)).unwrap();
    edits.delete(a).unwrap();
    assert!(edits.strokes.is_empty() && edits.shapes.len() == 1);
    edits.delete(b).unwrap();
    assert_eq!(edits.shapes.len(), 0);
}

#[test]
fn delete_attached_removes_only_that_ways_shapes() {
    let mut edits = TerrainEdits::default();
    let mut mine = shape(ShapeKind::Ditch);
    mine.attached = Some(Attached::Way(ElementId::User(3)));
    let mut other = shape(ShapeKind::Ditch);
    other.attached = Some(Attached::Way(ElementId::Osm(55)));
    edits.add_shape(mine.clone()).unwrap();
    let keep1 = edits.add_shape(other).unwrap();
    let keep2 = edits.add_shape(shape(ShapeKind::Pad)).unwrap();
    edits.add_shape(mine).unwrap();
    assert_eq!(edits.delete_attached(ElementId::User(3)), 2);
    let ids: Vec<u64> = edits.shapes.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![keep1, keep2]);
    assert_eq!(edits.delete_attached(ElementId::User(3)), 0);
}

#[test]
fn attached_to_a_model_round_trips() {
    let text = r#"
format = 1
next_id = 3

[[shape]]
id = 1
kind = "pad"
ring = [[47.5, 12.9], [47.501, 12.9], [47.501, 12.901]]
target = { offset = 0.0 }
attached = { model = 3 }

[[shape]]
id = 2
kind = "ditch"
line = [[47.5, 12.9], [47.51, 12.9]]
width_m = 4.0
height_m = 1.0
attached = { bridge = 4 }
"#;
    let edits = TerrainEdits::parse(text).unwrap();
    assert_eq!(edits.shapes[0].attached, Some(Attached::Model(3)));
    assert_eq!(edits.shapes[1].attached, Some(Attached::Bridge(4)));

    let dir = tempfile::tempdir().unwrap();
    edits.save(dir.path()).unwrap();
    let written = std::fs::read_to_string(dir.path().join("edits/terrain.toml")).unwrap();
    assert!(written.contains("model = 3"), "{written}");
    assert!(written.contains("bridge = 4"), "{written}");
    assert_eq!(TerrainEdits::load(dir.path()).unwrap(), edits);

    // an id of 0 is not one any edit file gives out
    let bad = text.replace("model = 3", "model = 0");
    assert!(matches!(
        TerrainEdits::parse(&bad),
        Err(EditsError::Invalid { .. })
    ));
    let mut edits = TerrainEdits::default();
    let mut zero = shape(ShapeKind::Ditch);
    zero.attached = Some(Attached::Bridge(0));
    assert!(edits.add_shape(zero).is_err());
    assert_eq!(edits, TerrainEdits::default());
}

#[test]
fn deleting_a_model_deletes_its_shapes() {
    let mut edits = TerrainEdits::default();
    let mut mine = shape(ShapeKind::Pad);
    mine.attached = Some(Attached::Model(3));
    let mut bridge = shape(ShapeKind::Ditch);
    bridge.attached = Some(Attached::Bridge(4));
    let mut other = shape(ShapeKind::Pad);
    other.attached = Some(Attached::Way(ElementId::Osm(55)));
    edits.add_shape(mine.clone()).unwrap();
    edits.add_shape(bridge.clone()).unwrap();
    let keep = edits.add_shape(other).unwrap();
    edits.add_shape(mine).unwrap();
    assert_eq!(edits.delete_attached_to(&Attached::Bridge(4)), 1);
    let ids: Vec<u64> = edits.shapes.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![1, keep, 4]);
    assert_eq!(edits.delete_attached_to(&Attached::Model(3)), 2);
    assert_eq!(edits.shapes.len(), 1);
    assert_eq!(edits.delete_attached_to(&Attached::Model(3)), 0);
    // the way form is the same call
    assert_eq!(
        edits.delete_attached_to(&Attached::Way(ElementId::Osm(55))),
        1
    );
    assert_eq!(edits.shapes.len(), 0);
}

#[test]
fn the_ids_come_in_creation_order() {
    let mut edits = TerrainEdits::default();
    assert_eq!(edits.add_stroke(stroke(BrushTool::Lower, 1.0)).unwrap(), 1);
    assert_eq!(edits.add_shape(shape(ShapeKind::Fill)).unwrap(), 2);
    assert_eq!(edits.next_id, 3);
}

#[test]
fn stroke_type_is_plain_data() {
    let s = Stroke {
        id: 1,
        tool: BrushTool::Raise,
        points: pts(1),
        radius_m: 1.0,
        strength: 1.0,
        stage: Stage::default(),
        by: By::User,
    };
    assert_eq!(s.clone(), s);
    assert_eq!(Stage::default(), Stage::Ground);
}
