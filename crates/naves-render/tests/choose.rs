// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which objects of the 3D view are drawn as their model and which models have to be loaded for that. No GPU.

use std::collections::BTreeSet;
use std::sync::Arc;

use naves_render::{
    Camera, Chosen, DVec3, Instance, Marks, ObjectKey, ObjectSet, Objects, StandInKind,
    TRIANGLE_BUDGET, Tiling, choose_models,
};

/// The picture the tests work with: 1000 pixels high, so that a metre 400 m away takes 10 pixels at a field of view
/// of 90 degrees.
const SIZE: (u32, u32) = (1000, 1000);

/// A box of `half` metres to each side and `tall` metres high at `at`, not turned: model x is east, model y up,
/// model z north. It is drawn as `model`.
fn block(id: u64, at: [f32; 3], half: f32, tall: f32, model: Option<&str>) -> Instance {
    Instance {
        key: ObjectKey::Placed(id),
        matrix: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [at[0], at[1], at[2], 1.0],
        ],
        bbox_min: [-half, 0.0, -half],
        bbox_max: [half, tall, half],
        kind: StandInKind::Building,
        lift: [0.0; 4],
        model: model.map(Arc::from),
    }
}

/// A box of `side` metres to each side and as high, drawn as `model`, whose nearest point stands `dist` metres in
/// front of the eye of [`camera`].
fn box_at(id: u64, dist: f32, side: f32, model: &str) -> Instance {
    block(
        id,
        [200.0, dist + side - 205.0, 10.0],
        side,
        side,
        Some(model),
    )
}

/// The same of 10 m, the size of a house.
fn house(id: u64, dist: f32, model: &str) -> Instance {
    box_at(id, dist, 5.0, model)
}

/// Looking north from 15 m up over the map middle, with a field of view of 90 degrees.
fn camera() -> Camera {
    Camera {
        eye: DVec3::new(200.0, -205.0, 15.0),
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 90.0_f64.to_radians(),
    }
}

/// `instances` sorted into the tiles of a map of 512 m.
fn objects(instances: Vec<Instance>) -> Objects {
    Objects::new(
        instances,
        Tiling {
            tile_m: 64.0,
            count: 8,
        },
    )
}

/// `instances` as one set that is not faded.
fn set(instances: Vec<Instance>) -> ObjectSet {
    ObjectSet::new(objects(instances), 1.0)
}

/// What `chosen` draws, as the keys of the objects, in the order it draws them. `sets` are the objects of the sets
/// that were given to [`choose_models`].
fn drawn(chosen: &Chosen, sets: &[&Objects]) -> Vec<ObjectKey> {
    chosen
        .drawn
        .iter()
        .filter_map(|&(set, index)| Some(sets.get(set)?.instances().get(index)?.key.clone()))
        .collect()
}

/// A reader that knows each model in `triangles` with that many triangles; every other model is not loaded.
fn loader(triangles: &[(&str, u64)]) -> impl Fn(&str) -> Option<u64> {
    let known: Vec<(String, u64)> = triangles
        .iter()
        .map(|&(name, count)| (name.to_owned(), count))
        .collect();
    move |name| {
        known
            .iter()
            .find(|(known, _)| known == name)
            .map(|&(_, count)| count)
    }
}

/// The names of the models that `chosen` wants.
fn names(chosen: &Chosen) -> Vec<String> {
    chosen
        .wanted
        .iter()
        .map(std::string::ToString::to_string)
        .collect()
}

#[test]
fn a_loaded_model_near_the_camera_is_drawn() {
    let sets = [set(vec![house(1, 400.0, "house")])];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[("house", 40)]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, [(0, 0)]);
    assert_eq!(names(&chosen), ["house"]);
}

#[test]
fn one_that_is_not_loaded_is_wanted_and_a_box() {
    let sets = [set(vec![house(1, 400.0, "house")])];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, []);
    assert_eq!(names(&chosen), ["house"]);
}

#[test]
fn an_instance_without_a_model_is_never_chosen() {
    let mut without = house(1, 400.0, "house");
    without.model = None;
    // roads, bridges, plants and unknown models stay boxes whatever model they name
    let of = |id: u64, kind: StandInKind| Instance {
        kind,
        ..house(id, 400.0, "house")
    };
    let sets = [set(vec![
        without,
        of(2, StandInKind::Road),
        of(3, StandInKind::Bridge),
        of(4, StandInKind::Plant),
        of(5, StandInKind::Unknown),
    ])];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[("house", 40)]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, []);
    assert_eq!(chosen.wanted, []);
}

#[test]
fn a_box_smaller_than_12_pixels_stays_a_box() {
    let of = |dist| {
        choose_models(
            &camera(),
            SIZE,
            &[set(vec![house(1, dist, "house")])],
            &Marks::default(),
            &loader(&[("house", 40)]),
            TRIANGLE_BUDGET,
        )
    };
    // 5000 / 400 is 12.5 pixels, 5000 / 420 is 11.9
    assert_eq!(of(400.0).drawn, [(0, 0)]);
    let far = of(420.0);
    assert_eq!(far.drawn, []);
    // what is too small for a model is not wanted either
    assert_eq!(far.wanted, []);
}

#[test]
fn the_nearest_come_first_until_the_budget_ends() {
    let objects = objects(vec![
        house(1, 300.0, "near"),
        house(2, 350.0, "middle"),
        house(3, 400.0, "far"),
        box_at(4, 450.0, 10.0, "small"),
    ]);
    let chosen = choose_models(
        &camera(),
        SIZE,
        &[ObjectSet::new(objects.clone(), 1.0)],
        &Marks::default(),
        &loader(&[("near", 40), ("middle", 40), ("far", 40), ("small", 10)]),
        100,
    );
    assert_eq!(
        drawn(&chosen, &[&objects]),
        [ObjectKey::Placed(1), ObjectKey::Placed(2)]
    );
    // the third would make 120 triangles, and the fourth behind it is not drawn either, however small it is
    assert_eq!(names(&chosen), ["near", "middle", "far"]);
}

#[test]
fn the_first_that_does_not_fit_stays_wanted_and_none_behind_it() {
    let objects = objects(vec![
        house(1, 300.0, "near"),
        house(2, 350.0, "middle"),
        box_at(3, 450.0, 10.0, "small"),
    ]);
    let chosen = choose_models(
        &camera(),
        SIZE,
        &[ObjectSet::new(objects.clone(), 1.0)],
        &Marks::default(),
        &loader(&[("near", 40), ("middle", 40), ("small", 1)]),
        70,
    );
    assert_eq!(drawn(&chosen, &[&objects]), [ObjectKey::Placed(1)]);
    // a model that is not wanted is dropped: without the one that does not fit it would be loaded again and again
    assert_eq!(names(&chosen), ["near", "middle"]);
}

#[test]
fn the_selected_one_is_drawn_whatever_it_costs() {
    let objects = objects(vec![house(1, 1700.0, "house")]);
    let sets = [ObjectSet::new(objects.clone(), 1.0)];
    let house = loader(&[("house", 40)]);
    // 5000 / 1700 is 2.9 pixels, which is too small for a model of its own
    let unmarked = choose_models(&camera(), SIZE, &sets, &Marks::default(), &house, 0);
    assert_eq!(unmarked.drawn, []);
    let selected = Marks {
        selected: vec![ObjectKey::Placed(1)],
        ..Marks::default()
    };
    assert_eq!(
        drawn(
            &choose_models(&camera(), SIZE, &sets, &selected, &house, 0),
            &[&objects]
        ),
        [ObjectKey::Placed(1)]
    );
    let hovered = Marks {
        hovered: Some(ObjectKey::Placed(1)),
        ..Marks::default()
    };
    assert_eq!(
        drawn(
            &choose_models(&camera(), SIZE, &sets, &hovered, &house, 0),
            &[&objects]
        ),
        [ObjectKey::Placed(1)]
    );
}

#[test]
fn gone_hidden_and_faded_out_ones_are_neither_drawn_nor_wanted() {
    let mut solid = ObjectSet::new(
        objects(vec![house(1, 400.0, "gone"), house(2, 350.0, "hidden")]),
        1.0,
    );
    solid.gone = Arc::new(BTreeSet::from([ObjectKey::Placed(1)]));
    // a set of its own, so that the one above does not draw it
    let faded = ObjectSet::new(objects(vec![house(3, 300.0, "faded")]), 0.0);
    let marks = Marks {
        hidden: Some(ObjectKey::Placed(2)),
        ..Marks::default()
    };
    let chosen = choose_models(
        &camera(),
        SIZE,
        &[solid, faded],
        &marks,
        &loader(&[("gone", 40), ("hidden", 40), ("faded", 40)]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, []);
    assert_eq!(chosen.wanted, []);
}

#[test]
fn a_wanted_model_is_named_once() {
    let sets = [set(vec![
        house(1, 400.0, "house"),
        house(2, 380.0, "house"),
    ])];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, []);
    assert_eq!(names(&chosen), ["house"]);
    // the nearest model first, each of the others once
    let sets = [set(vec![house(1, 400.0, "far"), house(2, 300.0, "near")])];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(names(&chosen), ["near", "far"]);
}

#[test]
fn out_of_view_is_not_wanted() {
    let sets = [set(vec![house(1, 400.0, "house")])];
    let behind = Camera {
        yaw: std::f64::consts::PI,
        ..camera()
    };
    let chosen = choose_models(
        &behind,
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[("house", 40)]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, []);
    assert_eq!(chosen.wanted, []);
}

#[test]
fn a_camera_that_cannot_be_measured_chooses_nothing() {
    let sets = [set(vec![house(1, 400.0, "house")])];
    let house = loader(&[("house", 40)]);
    let empty = |camera: &Camera, size: (u32, u32)| {
        let chosen = choose_models(camera, size, &sets, &Marks::default(), &house, 0);
        assert_eq!(chosen, Chosen::default());
    };
    empty(
        &Camera {
            eye: DVec3::NAN,
            ..camera()
        },
        SIZE,
    );
    empty(
        &Camera {
            fov_y: f64::NAN,
            ..camera()
        },
        SIZE,
    );
    empty(
        &Camera {
            fov_y: 0.0,
            ..camera()
        },
        SIZE,
    );
    empty(
        &Camera {
            fov_y: -1.0,
            ..camera()
        },
        SIZE,
    );
    empty(&camera(), (1000, 0));
    empty(&camera(), (0, 1000));
    // a camera that does not look anywhere would have every tile in view
    empty(
        &Camera {
            yaw: f64::NAN,
            ..camera()
        },
        SIZE,
    );
    empty(
        &Camera {
            pitch: f64::INFINITY,
            ..camera()
        },
        SIZE,
    );
}

#[test]
fn the_triangles_of_a_marked_one_leave_less_room_for_the_others() {
    let objects = objects(vec![house(1, 400.0, "marked"), house(2, 350.0, "near")]);
    let sets = [ObjectSet::new(objects.clone(), 1.0)];
    let marks = Marks {
        selected: vec![ObjectKey::Placed(1)],
        ..Marks::default()
    };
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &marks,
        &loader(&[("marked", 40), ("near", 40)]),
        50,
    );
    // 40 of the 50 triangles are spent on the marked one, so the nearer one stays a box
    assert_eq!(drawn(&chosen, &[&objects]), [ObjectKey::Placed(1)]);
    assert_eq!(names(&chosen), ["marked", "near"]);
}

#[test]
fn a_set_that_is_not_drawn_does_not_shift_the_index() {
    let objects = objects(vec![house(1, 400.0, "house")]);
    let hidden = ObjectSet::new(objects.clone(), 0.0);
    let drawn_set = ObjectSet::new(objects.clone(), 1.0);
    let chosen = choose_models(
        &camera(),
        SIZE,
        &[hidden, drawn_set],
        &Marks::default(),
        &loader(&[("house", 40)]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, [(1, 0)]);
    assert_eq!(
        drawn(&chosen, &[&objects, &objects]),
        [ObjectKey::Placed(1)]
    );
}

#[test]
fn the_marks_come_first_in_wanted_then_the_nearest() {
    // the marked one comes first although it is the farthest, and although it is not loaded
    let sets = [set(vec![
        house(1, 450.0, "marked"),
        house(2, 300.0, "near"),
    ])];
    let marks = Marks {
        selected: vec![ObjectKey::Placed(1)],
        ..Marks::default()
    };
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &marks,
        &loader(&[]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(chosen.drawn, []);
    assert_eq!(names(&chosen), ["marked", "near"]);
    // at the same distance the set decides,
    let sets = [
        set(vec![house(1, 400.0, "first set")]),
        set(vec![house(2, 400.0, "second set")]),
    ];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(names(&chosen), ["first set", "second set"]);
    // and within a set the instance: index 0 is the first given, and same distances keep that order
    let sets = [set(vec![
        house(1, 400.0, "earlier instance"),
        house(2, 400.0, "later instance"),
    ])];
    let chosen = choose_models(
        &camera(),
        SIZE,
        &sets,
        &Marks::default(),
        &loader(&[]),
        TRIANGLE_BUDGET,
    );
    assert_eq!(names(&chosen), ["earlier instance", "later instance"]);
}
