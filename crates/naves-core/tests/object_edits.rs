// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `edits/objects.toml`: placed models, edits of generated objects and bridge replacements.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::edits::{
    BridgeReplacement, By, Earthwork, EditsError, ElementId, HeightMode, MAX_BRIDGE_WAYS,
    NewBridge, NewModel, NewObjectEdit, ObjectAction, ObjectEdit, ObjectEdits, PlacedModel,
};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{ObjectId, Override, Overrides, PinnedEdit};
use naves_core::project::Project;

fn model(file: &str) -> NewModel {
    NewModel {
        model: file.to_string(),
        at: (47.55, 12.9),
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    }
}

fn edit(object: &str, action: ObjectAction) -> NewObjectEdit {
    NewObjectEdit {
        object: object.parse().unwrap(),
        generated_model: "dz/roads/asf1_6.p3d".to_string(),
        generated_at: (47.55, 12.9),
        generated_yaw_deg: 0.0,
        edit: action,
        by: By::User,
    }
}

fn bridge(at: (f64, f64), ways: Vec<ElementId>) -> NewBridge {
    NewBridge {
        at,
        ways,
        model: "dz/bridges/bridge_stone_25.p3d".to_string(),
        yaw_deg: None,
        offset_m: 0.0,
        earthwork: Earthwork::Fit,
        by: By::User,
    }
}

fn invalid_what(r: Result<impl std::fmt::Debug, EditsError>) -> String {
    match r {
        Err(EditsError::Invalid { what, .. }) => what,
        Err(other) => format!("not Invalid: {other}"),
        Ok(value) => format!("no error: {value:?}"),
    }
}

/// A file with one entry of each kind, so that `validate` can be checked through it.
fn one_of_each() -> ObjectEdits {
    let mut edits = ObjectEdits {
        next_id: 4,
        ..ObjectEdits::default()
    };
    edits
        .models
        .push(PlacedModel::from_new(1, model("dz/x.p3d")));
    edits.objects.push(ObjectEdit::from_new(
        2,
        edit("road/1:1-2/0", ObjectAction::Deleted),
    ));
    edits.bridges.push(BridgeReplacement::from_new(
        3,
        bridge((47.55, 12.9), vec![ElementId::Osm(9)]),
    ));
    edits
}

#[test]
fn an_object_file_round_trips() {
    let mut edits = ObjectEdits::default();

    let ground = edits
        .add_model(model("dz/structures/roads/parts/asf1_6.p3d"))
        .unwrap();
    let mut raised = model("dz/rocks/rock_big.p3d");
    raised.at = (47.551, 12.901);
    raised.yaw_deg = 45.0;
    raised.scale = 2.5;
    raised.height = HeightMode::Offset(1.5);
    raised.earthwork = Some(Earthwork::None);
    raised.by = By::Ai;
    let offset = edits.add_model(raised).unwrap();
    let mut flat = model("dz/rocks/rock_small.p3d");
    flat.earthwork = Some(Earthwork::Fit);
    let fitted = edits.add_model(flat).unwrap();

    let moved = edits
        .set_object_edit(edit(
            "road/123:1-5/4",
            ObjectAction::Moved {
                at: (47.5502, 12.9002),
                yaw_deg: 12.5,
            },
        ))
        .unwrap();
    let deleted = edits
        .set_object_edit(edit("road/123:1-5/5", ObjectAction::Deleted))
        .unwrap();
    let replaced = edits
        .set_object_edit(edit(
            "road/123:1-5/6",
            ObjectAction::Replaced {
                model: "dz/roads/asf3_25.p3d".to_string(),
            },
        ))
        .unwrap();

    let mut span = bridge((47.56, 12.91), vec![ElementId::Osm(9), ElementId::User(2)]);
    span.yaw_deg = Some(-90.0);
    span.offset_m = -1.25;
    span.earthwork = Earthwork::None;
    span.by = By::Ai;
    let bridge_id = edits.set_bridge(span).unwrap();

    assert_eq!(
        [ground, offset, fitted, moved, deleted, replaced, bridge_id],
        [1, 2, 3, 4, 5, 6, 7]
    );
    assert_eq!(edits.next_id, 8);

    let dir = tempfile::tempdir().unwrap();
    edits.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("edits/objects.toml")).unwrap();
    assert!(
        text.contains("[[model]]") && text.contains("[[object]]") && text.contains("[[bridge]]"),
        "{text}"
    );
    assert_eq!(ObjectEdits::load(dir.path()).unwrap(), edits);
    // the operations store a yaw in 0..360
    assert_eq!(edits.bridges[0].yaw_deg, Some(270.0));
    assert_eq!(edits.models[1].height, HeightMode::Offset(1.5));
}

#[test]
fn a_missing_file_is_no_edits() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        ObjectEdits::load(dir.path()).unwrap(),
        ObjectEdits::default()
    );
}

/// An `edits/objects.toml` as an older Náves wrote it, with a bridge replacement scaled to its span.
const LEGACY_SCALE: &str = "\
format = 1
next_id = 2

[[bridge]]
id = 1
scale = 0.6
at = [47.55, 12.9]
ways = [9]
model = \"dz/bridges/bridge_stone_25.p3d\"
offset_m = 0.0
";

#[test]
fn a_bridge_scale_of_an_old_file_is_read_and_never_written() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("edits")).unwrap();
    std::fs::write(dir.path().join("edits/objects.toml"), LEGACY_SCALE).unwrap();

    // an old file still loads, the scale it gave and all
    let edits = ObjectEdits::load(dir.path()).unwrap();
    assert_eq!(edits.bridges.len(), 1);
    assert_eq!(edits.bridges[0].scale, Some(0.6));

    // a save drops it: the model is laid at its own size, so a scale says nothing
    edits.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("edits/objects.toml")).unwrap();
    assert!(!text.contains("scale"), "{text}");
    assert_eq!(
        ObjectEdits::load(dir.path()).unwrap().bridges[0].scale,
        None
    );

    // a value that never was a scale is refused, as before
    let bad = LEGACY_SCALE.replace("scale = 0.6", "scale = 7.0");
    assert_eq!(invalid_what(ObjectEdits::parse(&bad)), "bridge 1");
}

#[test]
fn heights_and_earthwork_read_as_their_names() {
    let text = r#"
format = 1
next_id = 3

[[model]]
id = 1
model = "dz/x.p3d"
at = [47.55, 12.9]
yaw_deg = 10.0

[[model]]
id = 2
model = "dz/y.p3d"
at = [47.55, 12.9]
yaw_deg = 10.0
scale = 2.0
height = { offset = 3.5 }
earthwork = "none"
"#;
    let edits = ObjectEdits::parse(text).unwrap();
    assert_eq!(edits.models[0].height, HeightMode::Ground);
    assert_eq!(edits.models[0].earthwork, None);
    assert_eq!(edits.models[0].scale.to_bits(), 1.0_f64.to_bits());
    assert_eq!(edits.models[1].height, HeightMode::Offset(3.5));
    assert_eq!(edits.models[1].earthwork, Some(Earthwork::None));
    assert_eq!(edits.models[1].scale.to_bits(), 2.0_f64.to_bits());
    assert_eq!(edits.models[1].by, By::User);
}

#[test]
fn model_paths_are_checked() {
    let long = "a".repeat(257);
    for path in [
        "/abs.p3d",
        "C:\\x.p3d",
        "a/../b.p3d",
        "a//b.p3d",
        "",
        long.as_str(),
        "a\u{7}.p3d",
        "\\\\server\\share\\x.p3d",
        "dir/",
    ] {
        let mut edits = ObjectEdits::default();
        assert_eq!(
            invalid_what(edits.add_model(model(path))),
            "new model",
            "{path:?}"
        );
        // Through the file, so the entry's id shows in `what`.
        let mut file = ObjectEdits {
            next_id: 2,
            ..ObjectEdits::default()
        };
        file.models.push(PlacedModel::from_new(1, model(path)));
        assert_eq!(
            invalid_what(file.validate().map(|()| 0)),
            "model 1",
            "{path:?}"
        );
        // And every place a model path is written takes the same check.
        let mut object = ObjectEdits {
            next_id: 2,
            ..ObjectEdits::default()
        };
        let mut bad = edit("road/1:1-2/0", ObjectAction::Deleted);
        bad.generated_model = path.to_string();
        object.objects.push(ObjectEdit::from_new(1, bad));
        assert_eq!(
            invalid_what(object.validate().map(|()| 0)),
            "object 1",
            "{path:?}"
        );
        let mut bridge_file = one_of_each();
        bridge_file.bridges[0].model = path.to_string();
        assert_eq!(
            invalid_what(bridge_file.validate().map(|()| 0)),
            "bridge 3",
            "{path:?}"
        );
        let replacement = ObjectAction::Replaced {
            model: path.to_string(),
        };
        let mut replaced = ObjectEdits {
            next_id: 2,
            ..ObjectEdits::default()
        };
        replaced
            .objects
            .push(ObjectEdit::from_new(1, edit("road/1:1-2/0", replacement)));
        assert_eq!(
            invalid_what(replaced.validate().map(|()| 0)),
            "object 1",
            "{path:?}"
        );
    }

    // a Windows path with backslashes is what the build writes
    let mut edits = ObjectEdits::default();
    edits
        .add_model(model("dz\\structures\\roads\\parts\\asf3_25.p3d"))
        .unwrap();
}

#[test]
fn limits_are_enforced() {
    let mut edits = ObjectEdits::default();

    let mut small = model("dz/x.p3d");
    small.scale = 0.05;
    assert_eq!(invalid_what(edits.add_model(small)), "new model");
    let mut big = model("dz/x.p3d");
    big.scale = 10.5;
    assert!(edits.add_model(big).is_err());
    let mut high = model("dz/x.p3d");
    high.height = HeightMode::Offset(100.5);
    assert!(edits.add_model(high).is_err());
    let mut turned = model("dz/x.p3d");
    turned.yaw_deg = 721.0;
    assert!(edits.add_model(turned).is_err());
    let mut nowhere = model("dz/x.p3d");
    nowhere.at = (f64::NAN, 12.9);
    assert!(edits.add_model(nowhere).is_err());

    let many: Vec<ElementId> = (1..=MAX_BRIDGE_WAYS + 1)
        .map(|n| ElementId::Osm(i64::try_from(n).unwrap()))
        .collect();
    assert_eq!(many.len(), 17);
    assert!(edits.set_bridge(bridge((47.55, 12.9), many)).is_err());
    assert!(edits.set_bridge(bridge((47.55, 12.9), Vec::new())).is_err());
    let mut deep = bridge((47.55, 12.9), vec![ElementId::Osm(1)]);
    deep.offset_m = -101.0;
    assert!(edits.set_bridge(deep).is_err());

    let mut moved = edit(
        "road/1:1-2/0",
        ObjectAction::Moved {
            at: (47.55, 12.9),
            yaw_deg: 0.0,
        },
    );
    moved.generated_at = (47.55, f64::INFINITY);
    assert!(edits.set_object_edit(moved).is_err());

    assert_eq!(edits, ObjectEdits::default());

    // `next_id` must be above every id
    let mut file = one_of_each();
    file.next_id = 3;
    assert_eq!(invalid_what(file.validate().map(|()| 0)), "bridge 3");
    let mut twice = one_of_each();
    twice.bridges[0].id = 1;
    assert_eq!(invalid_what(twice.validate().map(|()| 0)), "bridge 1");
    let mut zero = one_of_each();
    zero.models[0].id = 0;
    assert_eq!(invalid_what(zero.validate().map(|()| 0)), "model 0");

    let text = "format = 1\nnext_id = 1\n[[model]]\nid = 1\nmodel = \"a.p3d\"\nat = [47.5, 12.9]\nyaw_deg = 0.0\n";
    assert!(matches!(
        ObjectEdits::parse(text),
        Err(EditsError::Invalid { .. })
    ));
    assert!(ObjectEdits::parse(&text.replace("next_id = 1", "next_id = 2")).is_ok());
    assert!(ObjectEdits::parse(&format!("{text}bogus = 1\n")).is_err());
    assert!(ObjectEdits::parse("format = 2\n").is_err());
}

#[test]
fn one_edit_per_object() {
    let mut edits = ObjectEdits::default();
    let first = edits
        .set_object_edit(edit(
            "road/1:1-2/0",
            ObjectAction::Moved {
                at: (47.55, 12.9),
                yaw_deg: 5.0,
            },
        ))
        .unwrap();
    let second = edits
        .set_object_edit(edit("road/1:1-2/0", ObjectAction::Deleted))
        .unwrap();
    let other = edits
        .set_object_edit(edit("road/1:1-2/1", ObjectAction::Deleted))
        .unwrap();
    assert_eq!(first, second);
    assert_ne!(first, other);
    assert_eq!(edits.objects.len(), 2);
    assert_eq!(edits.objects[0].id, first);
    assert_eq!(edits.objects[0].edit, ObjectAction::Deleted);
    assert_eq!(edits.next_id, 3);
}

#[test]
fn one_replacement_per_bridge() {
    const HALF_M: f64 = 0.5 / 111_320.0;
    let mut edits = ObjectEdits::default();
    let ways = vec![ElementId::Osm(9)];
    let first = edits
        .set_bridge(bridge((47.55, 12.9), ways.clone()))
        .unwrap();
    // half a metre away, and a way in common: the same span
    let second = edits
        .set_bridge(bridge((47.55, 12.9 + HALF_M), ways.clone()))
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(edits.bridges.len(), 1);
    assert_eq!(edits.bridges[0].id, first);
    assert_eq!(edits.bridges[0].at.1.to_bits(), (12.9 + HALF_M).to_bits());
    assert_eq!(edits.next_id, 2);

    // another way and far away: a span of its own
    let third = edits
        .set_bridge(bridge((47.6, 12.9), vec![ElementId::Osm(10)]))
        .unwrap();
    assert_ne!(first, third);
    assert_eq!(edits.bridges.len(), 2);
    // the same place with no way in common: another span too
    let fourth = edits
        .set_bridge(bridge((47.55, 12.9), vec![ElementId::Osm(11)]))
        .unwrap();
    assert_ne!(first, fourth);
    assert_eq!(edits.bridges.len(), 3);
}

#[test]
fn yaw_is_normalised() {
    let mut edits = ObjectEdits::default();
    let mut turned = model("dz/x.p3d");
    turned.yaw_deg = -90.0;
    let id = edits.add_model(turned).unwrap();
    assert_eq!(edits.models[0].yaw_deg.to_bits(), 270.0_f64.to_bits());

    let mut round = model("dz/y.p3d");
    round.yaw_deg = 720.0;
    edits.add_model(round).unwrap();
    assert_eq!(edits.models[1].yaw_deg.to_bits(), 0.0_f64.to_bits());

    edits.replace_model(id, model("dz/z.p3d")).unwrap();
    assert_eq!(edits.models[0].yaw_deg.to_bits(), 0.0_f64.to_bits());
    assert_eq!(edits.models[0].model, "dz/z.p3d");

    edits
        .set_object_edit(edit(
            "road/1:1-2/0",
            ObjectAction::Moved {
                at: (47.55, 12.9),
                yaw_deg: -0.5,
            },
        ))
        .unwrap();
    assert_eq!(
        edits.objects[0].edit,
        ObjectAction::Moved {
            at: (47.55, 12.9),
            yaw_deg: 359.5,
        }
    );

    let mut span = bridge((47.55, 12.9), vec![ElementId::Osm(1)]);
    span.yaw_deg = Some(-180.0);
    edits.set_bridge(span).unwrap();
    assert_eq!(edits.bridges[0].yaw_deg, Some(180.0));
}

#[test]
fn ops_leave_the_set_unchanged_on_error() {
    let mut edits = ObjectEdits::default();
    let id = edits.add_model(model("dz/x.p3d")).unwrap();
    let bridge_id = edits
        .set_bridge(bridge((47.55, 12.9), vec![ElementId::Osm(9)]))
        .unwrap();
    let edit_id = edits
        .set_object_edit(edit("road/1:1-2/0", ObjectAction::Deleted))
        .unwrap();
    let before = edits.clone();

    let mut bad = model("/abs.p3d");
    bad.scale = 0.01;
    assert!(edits.add_model(bad.clone()).is_err());
    assert!(edits.replace_model(id, bad).is_err());
    assert!(edits.replace_model(99, model("dz/y.p3d")).is_err());
    assert!(edits.delete(99).is_err());
    assert!(edits.set_bridge(bridge((47.55, 12.9), Vec::new())).is_err());
    assert_eq!(edits, before);

    edits.replace_model(id, model("dz/y.p3d")).unwrap();
    assert_eq!(edits.models.len(), 1);
    assert_eq!(edits.models[0].id, id);
    assert_eq!(edits.models[0].model, "dz/y.p3d");

    // `delete` takes an entry of any of the three arrays, and `reset_object` one object's edit
    edits.delete(bridge_id).unwrap();
    assert_eq!(edits.bridges.len(), 0);
    edits.delete(edit_id).unwrap();
    assert_eq!(edits.objects.len(), 0);
    let object: ObjectId = "road/5:1-2/3".parse().unwrap();
    assert!(!edits.reset_object(&object));
    edits
        .set_object_edit(edit("road/5:1-2/3", ObjectAction::Deleted))
        .unwrap();
    assert!(edits.reset_object(&object));
    assert_eq!(edits.objects.len(), 0);
}

fn frame() -> MapGeo {
    MapGeo::new(&Project::new("Migration", 47.55, 12.9, 1000.0)).unwrap()
}

fn pinned(object: &str, at: (f64, f64), what: Override) -> PinnedEdit {
    PinnedEdit {
        id: object.parse().unwrap(),
        generated_model: "dz/roads/asf1_6.p3d".to_string(),
        generated_at: at,
        generated_yaw: 0.0,
        edit: what,
    }
}

#[test]
fn migration_takes_only_what_is_missing() {
    let frame = frame();
    let at = frame.to_map(47.55, 12.9).unwrap();
    let mut edits = ObjectEdits::default();
    edits
        .set_object_edit(edit("road/1:1-2/0", ObjectAction::Deleted))
        .unwrap();
    let old = Overrides {
        edits: vec![
            pinned("road/1:1-2/0", at, Override::Deleted),
            pinned(
                "road/1:1-2/1",
                at,
                Override::Moved {
                    x: at.0 + 12.0,
                    y: at.1 - 5.0,
                    yaw: 0.5,
                },
            ),
            pinned(
                "road/1:1-2/2",
                at,
                Override::Replaced {
                    model: "dz/roads/asf3_25.p3d".to_string(),
                },
            ),
        ],
    };

    assert_eq!(edits.migrate(&old, &frame).unwrap(), 2);
    assert_eq!(edits.objects.len(), 3);
    // what the set had keeps its id and its action, the two new ones follow in the file's order
    assert_eq!(edits.objects[0].id, 1);
    assert_eq!(edits.objects[0].edit, ObjectAction::Deleted);
    assert_eq!(edits.objects[1].object.to_string(), "road/1:1-2/1");
    assert_eq!(edits.objects[2].object.to_string(), "road/1:1-2/2");
    assert!(edits.objects.iter().all(|e| e.by == By::User));
    assert_eq!(edits.next_id, 4);

    // ... and the positions come back through the other direction
    let (back, unprojected) = edits.to_overrides(&frame);
    assert!(unprojected.is_empty(), "{unprojected:?}");
    assert_eq!(back.edits.len(), 3);
    let before = &old.edits[0].generated_at;
    let after = back.edits[0].generated_at;
    assert!(
        (after.0 - before.0).hypot(after.1 - before.1) < 0.01,
        "{after:?} {before:?}"
    );
    match (&old.edits[1].edit, &back.edits[1].edit) {
        (
            Override::Moved { x, y, yaw },
            Override::Moved {
                x: back_x,
                y: back_y,
                yaw: back_yaw,
            },
        ) => {
            assert!(
                (back_x - x).hypot(back_y - y) < 0.01,
                "{back_x} {back_y} vs {x} {y}"
            );
            assert!((back_yaw - yaw).abs() < 1e-9, "{back_yaw} {yaw}");
        }
        other => panic!("not both moved: {other:?}"),
    }
    assert_eq!(back.edits[1].id.to_string(), "road/1:1-2/1");
}

#[test]
fn a_position_outside_the_projection_is_reported() {
    let frame = frame();
    // positions that cannot be projected (`validate` refuses them, so these are built by hand)
    let mut far = ObjectEdit::from_new(1, edit("road/1:1-2/0", ObjectAction::Deleted));
    far.generated_at = (f64::NAN, 12.9);
    let mut moved = ObjectEdit::from_new(
        2,
        edit(
            "road/1:1-2/1",
            ObjectAction::Moved {
                at: (f64::NAN, 0.0),
                yaw_deg: 0.0,
            },
        ),
    );
    moved.generated_at = (47.55, 12.9);
    let edits = ObjectEdits {
        next_id: 3,
        objects: vec![far, moved],
        ..ObjectEdits::default()
    };

    let (overrides, unprojected) = edits.to_overrides(&frame);
    assert!(overrides.edits.is_empty(), "{:?}", overrides.edits);
    assert_eq!(unprojected.len(), 2, "{unprojected:?}");
    assert_eq!(unprojected[0].0, 1);
    assert!(unprojected[0].1.0.is_nan(), "{:?}", unprojected[0].1);
    assert_eq!(unprojected[1].0, 2);
    assert!(unprojected[1].1.0.is_nan(), "{:?}", unprojected[1].1);

    // the other direction refuses to invent a position, and leaves the set alone
    let old = Overrides {
        edits: vec![pinned("road/1:1-2/0", (-1.0e7, 0.0), Override::Deleted)],
    };
    assert!(matches!(
        ObjectEdits::from_overrides(&old, &frame),
        Err(EditsError::Invalid { .. })
    ));
    let mut set = ObjectEdits::default();
    set.set_object_edit(edit("road/1:1-2/9", ObjectAction::Deleted))
        .unwrap();
    let before = set.clone();
    assert!(matches!(
        set.migrate(&old, &frame),
        Err(EditsError::Invalid { .. })
    ));
    assert_eq!(set, before);
}

/// A wish for a building that was dropped: its id, and nothing else.
#[test]
fn the_file_round_trips_with_wanted() {
    let dir = tempfile::tempdir().unwrap();
    let mut edits = ObjectEdits::default();
    let building: ObjectId = "building/way/1234/0".parse().unwrap();
    let id = edits.set_wanted(building.clone(), By::User).unwrap();
    assert_eq!(id, 1);
    assert_eq!(edits.next_id, 2, "a wish takes an id like every entry");
    // one entry per building: a second wish keeps the first entry's id
    assert_eq!(edits.set_wanted(building.clone(), By::Ai).unwrap(), id);
    assert_eq!(edits.wanted.len(), 1);
    assert_eq!(edits.next_id, 2);
    assert_eq!(edits.wanted[0].by, By::Ai, "the newer wish counts");

    edits.save(dir.path()).unwrap();
    let path = dir.path().join("edits/objects.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[[wanted]]"), "{text}");
    assert!(text.contains("object = \"building/way/1234/0\""), "{text}");
    assert_eq!(ObjectEdits::load(dir.path()).unwrap(), edits);

    // `delete` takes a wish back, by its id
    let mut edits = ObjectEdits::load(dir.path()).unwrap();
    edits.delete(id).unwrap();
    assert_eq!(edits.wanted, Vec::new());
    assert_eq!(
        invalid_what(edits.delete(id)),
        "element 1",
        "a wish is gone like every entry"
    );

    // a file without a wish reads and writes as before: no key for the empty list
    ObjectEdits::default().save(dir.path()).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("wanted"), "{text}");
    assert_eq!(
        ObjectEdits::load(dir.path()).unwrap(),
        ObjectEdits::default()
    );
}

#[test]
fn a_wanted_id_of_another_preset_is_an_error() {
    let mut edits = ObjectEdits::default();
    let road: ObjectId = "road/123:1-5/4".parse().unwrap();
    assert_eq!(
        invalid_what(edits.set_wanted(road, By::User)),
        "new wanted building"
    );
    assert_eq!(edits.wanted, Vec::new());
    assert_eq!(edits.next_id, 1, "a refused wish takes no id");

    // the file is checked the same way, in the style of the other checks
    let text = "format = 1\nnext_id = 2\n\n[[wanted]]\nid = 1\nobject = \"road/123:1-5/4\"\n";
    assert_eq!(invalid_what(ObjectEdits::parse(text)), "wanted 1");
    // a wish for a building that is not one: a building id has slot 0 and `way` or `relation`
    let text = "format = 1\nnext_id = 2\n\n[[wanted]]\nid = 1\nobject = \"building/way/1234/1\"\n";
    assert_eq!(invalid_what(ObjectEdits::parse(text)), "wanted 1");
    // two wishes for one building
    let text = "\
format = 1
next_id = 3

[[wanted]]
id = 1
object = \"building/way/1234/0\"

[[wanted]]
id = 2
object = \"building/way/1234/0\"
";
    assert_eq!(invalid_what(ObjectEdits::parse(text)), "wanted 2");
    // and an id that is not below `next_id` or is used twice, as for every entry
    let text = "format = 1\nnext_id = 2\n\n[[wanted]]\nid = 2\nobject = \"building/way/1/0\"\n";
    assert_eq!(invalid_what(ObjectEdits::parse(text)), "wanted 2");
    let text = "\
format = 1
next_id = 3

[[model]]
id = 1
model = \"dz/x.p3d\"
at = [47.55, 12.9]
yaw_deg = 0.0

[[wanted]]
id = 1
object = \"building/way/1/0\"
";
    assert_eq!(invalid_what(ObjectEdits::parse(text)), "wanted 1");
}
