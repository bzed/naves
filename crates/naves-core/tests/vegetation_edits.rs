// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tree edits follow their tree across rebuilds (design 9.3).

use std::time::Instant;

use naves_core::objects::{GeneratedObject, ObjectId, Override, PinnedEdit};
use naves_core::vegetation::edits::{TREE_MATCH_M, apply_tree_edits};

const MODEL: &str = "dz\\plants\\tree\\t_picea.p3d";

fn id(tile: i32, slot: u32) -> ObjectId {
    ObjectId {
        preset: "veg".to_owned(),
        feature: format!("forest:{tile}:0"),
        slot,
    }
}

fn tree(tile: i32, slot: u32, at: (f64, f64)) -> GeneratedObject {
    GeneratedObject {
        id: id(tile, slot),
        model: MODEL.to_owned(),
        x: at.0,
        y: at.1,
        yaw: 0.5,
        scale: 1.1,
    }
}

fn edit(tile: i32, slot: u32, at: (f64, f64), what: Override) -> PinnedEdit {
    PinnedEdit {
        id: id(tile, slot),
        generated_model: MODEL.to_owned(),
        generated_at: at,
        generated_yaw: 0.5,
        edit: what,
    }
}

fn moved(x: f64, y: f64) -> Override {
    Override::Moved { x, y, yaw: 1.0 }
}

#[test]
fn an_edit_follows_its_tree_within_3_m() {
    // the rebuild put the tree 2 m from where it was
    let generated = vec![tree(0, 1, (12.0, 10.0)), tree(0, 2, (50.0, 50.0))];
    let edits = [edit(0, 1, (10.0, 10.0), moved(100.0, 100.0))];
    let (placed, orphans) = apply_tree_edits(generated, &edits);
    assert_eq!(orphans.len(), 0);
    assert_eq!(placed.len(), 2);
    assert_eq!(
        (placed[0].x, placed[0].y, placed[0].yaw),
        (100.0, 100.0, 1.0)
    );
    assert_eq!(placed[0].id, Some(id(0, 1)));
    assert_eq!((placed[1].x, placed[1].y), (50.0, 50.0));
}

#[test]
fn an_edit_whose_id_changed_follows_the_nearest_tree_of_its_model() {
    let generated = vec![tree(0, 9, (11.0, 10.0)), tree(0, 8, (12.5, 10.0))];
    let edits = [edit(0, 1, (10.0, 10.0), Override::Deleted)];
    let (placed, orphans) = apply_tree_edits(generated, &edits);
    assert_eq!(orphans.len(), 0);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].id, Some(id(0, 8)));
}

#[test]
fn an_edit_follows_its_id_whatever_the_model() {
    // a rebuild kept the id and the place but chose another model for the slot
    let mut other = tree(0, 1, (10.5, 10.0));
    other.model = "dz\\plants\\tree\\t_birch.p3d".to_owned();
    let edits = [edit(0, 1, (10.0, 10.0), Override::Deleted)];
    let (placed, orphans) = apply_tree_edits(vec![other.clone()], &edits);
    assert_eq!(placed.len(), 0);
    assert_eq!(orphans.len(), 0);
    let edits = [edit(0, 1, (10.0, 10.0), moved(70.0, 70.0))];
    let (placed, orphans) = apply_tree_edits(vec![other], &edits);
    assert_eq!(orphans.len(), 0);
    assert_eq!(placed.len(), 1);
    assert_eq!((placed[0].x, placed[0].y), (70.0, 70.0));
    assert!(placed[0].model.ends_with("t_birch.p3d"));
}

#[test]
fn on_the_same_distance_the_edit_with_the_first_id_wins() {
    // one tree, 1 m from both edits, which are not for its id
    let generated = vec![tree(0, 9, (10.0, 10.0))];
    let edits = [
        edit(0, 2, (11.0, 10.0), moved(80.0, 80.0)),
        edit(0, 1, (9.0, 10.0), moved(90.0, 90.0)),
    ];
    let (placed, orphans) = apply_tree_edits(generated, &edits);
    assert_eq!((placed[0].x, placed[0].y), (90.0, 90.0));
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, id(0, 2));
}

#[test]
fn an_edit_beyond_3_m_becomes_a_placed_object() {
    assert!((TREE_MATCH_M - 3.0).abs() < f64::EPSILON);
    let generated = vec![tree(0, 1, (14.0, 10.0))];
    let edits = [edit(
        0,
        1,
        (10.0, 10.0),
        Override::Replaced {
            model: "dz\\plants\\tree\\t_birch.p3d".to_owned(),
        },
    )];
    let (placed, orphans) = apply_tree_edits(generated, &edits);
    assert_eq!(placed.len(), 2);
    assert_eq!(placed[0].model, MODEL);
    assert_eq!(placed[1].id, None);
    assert_eq!(placed[1].model, "dz\\plants\\tree\\t_birch.p3d");
    assert_eq!((placed[1].x, placed[1].y, placed[1].yaw), (10.0, 10.0, 0.5));
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, id(0, 1));
    assert_eq!(orphans[0].at, (10.0, 10.0));
}

#[test]
fn a_deleted_tree_that_is_gone_clears_3_m() {
    let generated = vec![
        tree(0, 1, (11.0, 10.0)),
        tree(0, 2, (10.0, 12.9)),
        tree(0, 3, (10.0, 13.5)),
    ];
    // the edit's own id is not there any more, the model of the tree it deleted is another one
    let mut gone = edit(0, 7, (10.0, 10.0), Override::Deleted);
    gone.generated_model = "dz\\plants\\tree\\t_birch.p3d".to_owned();
    let (placed, orphans) = apply_tree_edits(generated, &[gone]);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].id, Some(id(0, 3)));
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, id(0, 7));
}

#[test]
fn two_edits_do_not_take_the_same_tree() {
    // one tree, two edits that both want it: the nearer takes it, the other is an orphan
    let generated = vec![tree(0, 5, (10.5, 10.0))];
    let edits = [
        edit(0, 1, (12.0, 10.0), moved(80.0, 80.0)),
        edit(0, 2, (10.0, 10.0), moved(90.0, 90.0)),
    ];
    let (placed, orphans) = apply_tree_edits(generated, &edits);
    assert_eq!(placed.len(), 2);
    assert_eq!((placed[0].x, placed[0].y), (90.0, 90.0));
    assert_eq!(placed[0].id, Some(id(0, 5)));
    assert_eq!(
        (placed[1].x, placed[1].y, placed[1].id.clone()),
        (80.0, 80.0, None)
    );
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, id(0, 1));
}

#[test]
fn a_thousand_edits_on_a_million_trees_stay_fast() {
    let mut generated = Vec::with_capacity(1_000_000);
    for row in 0..1000_u32 {
        for col in 0..1000_u32 {
            let tile = i32::try_from(row).unwrap();
            generated.push(tree(
                tile,
                col,
                (f64::from(col) * 6.0, f64::from(row) * 6.0),
            ));
        }
    }
    let edits: Vec<PinnedEdit> = (0..1000_u32)
        .map(|n| {
            let tile = i32::try_from(n).unwrap();
            let col = (n * 7) % 1000;
            let at = (f64::from(col) * 6.0 + 1.0, f64::from(n) * 6.0);
            match n % 3 {
                0 => edit(tile, col, at, Override::Deleted),
                1 => edit(tile, col, at, moved(-50.0, -50.0)),
                _ => {
                    // another model: the tree is not its tree, so it clears its place
                    let mut gone = edit(tile + 5000, col, at, Override::Deleted);
                    gone.generated_model = "dz\\plants\\tree\\t_birch.p3d".to_owned();
                    gone
                }
            }
        })
        .collect();
    let start = Instant::now();
    let (placed, orphans) = apply_tree_edits(generated, &edits);
    let took = start.elapsed();
    assert!(took.as_secs_f64() < 2.0, "took {took:?}");
    assert_eq!(placed.len(), 1_000_000 - 667);
    assert_eq!(orphans.len(), 333);
}
