// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of the pipes that the build lays last: those of a culvert, and those where a stream runs into the
//! fill of a road.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails loudly")]

mod common;

use std::path::Path;

use common::{project_water_along, project_water_culvert, project_water_fill, quiet, setup};
use naves_core::culvert::PIPE_PRESET;
use naves_core::edits::{By, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::PlacedObject;
use naves_core::project::Project;
use naves_core::validate::Rule;
use naves_export::generate::{Generated, Stages, generate_with};
use naves_export::testing::FakeEnv;

fn build(proj: &Path, p: &Project, env: &FakeEnv) -> Generated {
    let stages = Stages {
        water: true,
        rail: true,
        ..Stages::NO_PLANTS
    };
    let built = generate_with(proj, p, &env.tools(), stages, &quiet).unwrap();
    assert_eq!(built.objects.len(), built.heights.len());
    assert_eq!(built.objects.len(), built.pitches.len());
    assert_eq!(built.objects.len(), built.footprints.len());
    built
}

/// The pipes of `built` with their heights.
fn pipes(built: &Generated) -> Vec<(PlacedObject, f32)> {
    let all = built.objects.iter().cloned();
    all.zip(built.heights.iter().copied())
        .filter(|(o, _)| o.model.contains("concretepipe"))
        .collect()
}

fn orphans(built: &Generated) -> usize {
    let told = built.violations.iter();
    told.filter(|v| v.rule == Rule::OrphanedEdit).count()
}

/// Saves an edit for each of `edits`, an object and what is done to it.
fn save(proj: &Path, frame: &MapGeo, edits: &[(&PlacedObject, ObjectAction)]) {
    let mut file = ObjectEdits::default();
    for (object, edit) in edits {
        file.set_object_edit(NewObjectEdit {
            object: object.id.clone().unwrap(),
            generated_model: object.model.clone(),
            generated_at: frame.to_geo(object.x, object.y).unwrap(),
            generated_yaw_deg: object.yaw.to_degrees(),
            edit: edit.clone(),
            by: By::User,
        })
        .unwrap();
    }
    file.save(proj).unwrap();
}

#[test]
fn edits_of_pipes_do_what_they_say() {
    let mouths: &dyn Fn(&Path) -> Project = &|proj| project_water_fill(proj, 4.0);
    for (make, feature) in [(mouths, "mouth/600#0"), (&project_water_culvert, "611:")] {
        let (_dir, env, proj) = setup();
        let p = make(&proj);
        let before = build(&proj, &p, &env);
        let made = pipes(&before);
        assert!(made.len() >= 3, "{feature}: {made:?}");
        for (pipe, _) in &made {
            let id = pipe.id.as_ref().unwrap();
            assert!(id.preset == PIPE_PRESET && id.feature.starts_with(feature));
        }
        let frame = MapGeo::new(&p).unwrap();
        let (moved, height) = &made[0];
        let (deleted, _) = &made[1];
        let (replaced, replaced_height) = &made[2];
        let to = (moved.x + 40.0, moved.y + 5.0);
        let other = r"dz\structures\industrial\misc\other.p3d".to_string();
        save(
            &proj,
            &frame,
            &[
                (
                    moved,
                    ObjectAction::Moved {
                        at: frame.to_geo(to.0, to.1).unwrap(),
                        yaw_deg: 45.0,
                    },
                ),
                (deleted, ObjectAction::Deleted),
                (
                    replaced,
                    ObjectAction::Replaced {
                        model: other.clone(),
                    },
                ),
            ],
        );
        let after = build(&proj, &p, &env);
        assert_eq!(orphans(&after), 0, "{feature}: {:?}", after.violations);
        assert_eq!(after.objects_report.edited, 3, "{feature}");
        assert_eq!(after.objects.len(), before.objects.len() - 1, "{feature}");
        let now = pipes(&after);
        assert_eq!(now.len(), made.len() - 2, "{feature}: {now:?}");
        assert!(now.iter().all(|(pipe, _)| pipe.id != deleted.id));
        // the one pipe stands at its new place, as high and as large as it was
        let (pipe, stands) = now.iter().find(|(pipe, _)| pipe.id == moved.id).unwrap();
        assert!((pipe.x - to.0).hypot(pipe.y - to.1) < 0.1, "{pipe:?}");
        assert!((pipe.yaw.to_degrees() - 45.0).abs() < 0.01, "{pipe:?}");
        assert!((pipe.scale - moved.scale).abs() < 1e-9 && (stands - height).abs() < 1e-3);
        // the other model lies where the pipe lay
        let at = after.objects.iter().position(|o| o.id == replaced.id);
        let at = at.unwrap();
        assert_eq!(after.objects[at].model, other);
        assert!((after.heights[at] - replaced_height).abs() < 1e-3);
        // and what is kept free of plants goes with them
        for place in [(to.0, to.1), (deleted.x, deleted.y)] {
            let near = after
                .objects
                .iter()
                .zip(&after.footprints)
                .filter(|(o, _)| {
                    o.id.as_ref().is_some_and(|id| id.preset == PIPE_PRESET)
                        && (o.x - place.0).hypot(o.y - place.1) < 0.1
                });
            assert_eq!(near.count(), usize::from(place == to), "{feature}");
        }
    }
}

#[test]
fn an_edit_of_a_pipe_that_is_not_laid_any_more_is_told() {
    let (_dir, env, proj) = setup();
    let p = project_water_fill(&proj, 4.0);
    let (pipe, _) = pipes(&build(&proj, &p, &env)).remove(0);
    let frame = MapGeo::new(&p).unwrap();
    let to = (pipe.x + 40.0, pipe.y);
    let at = frame.to_geo(to.0, to.1).unwrap();
    // without the road there is no pipe
    let (_dir, env, proj) = setup();
    let (stream, hedge) = ([("waterway", "stream")], [("barrier", "hedge")]);
    let flat = project_water_along(&proj, &stream, &hedge, 40.0);
    save(
        &proj,
        &frame,
        &[(&pipe, ObjectAction::Moved { at, yaw_deg: 0.0 })],
    );
    let built = build(&proj, &flat, &env);
    assert_eq!(orphans(&built), 1, "{:?}", built.violations);
    let left = pipes(&built);
    assert_eq!(left.len(), 1, "{left:?}");
    let (kept, height) = &left[0];
    assert!(kept.id.is_none() && (kept.x - to.0).hypot(kept.y - to.1) < 0.1);
    let ground = built.heightmap.sample(kept.x, kept.y).height;
    assert!((height - ground).abs() < 1e-3);
    // one that deletes it has nothing left to do
    save(&proj, &frame, &[(&pipe, ObjectAction::Deleted)]);
    let built = build(&proj, &flat, &env);
    assert_eq!((orphans(&built), pipes(&built).len()), (0, 0));
}
