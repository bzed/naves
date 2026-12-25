// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mathematics of the gizmo: where its handles are on the screen, which one is under the pointer and what a drag of
//! it asks for, without a window and without a GPU.

use eframe::egui::{Pos2, Rect, Shape, Vec2, pos2, vec2};
use naves_core::objects::PlacedObject;
use naves_export::transform::{Orientation, object_matrix, object_transform};
use naves_render::{Camera, DVec2, DVec3};

use crate::gui::edit::gizmo::{
    Axis, Eye, GRAB_PT, Gizmo, Grip, Handle, Pull, SIZE_PT, Turn, WORLD_AXES, axes_of, level_axes,
};
use crate::gui::theme::gizmo as colours;
use crate::gui::viewport::gizmo::shapes;

use super::stand_ins::lightness;

const ANCHOR: DVec3 = DVec3::new(100.0, 200.0, 50.0);
const MOVE: [Handle; 3] = [
    Handle::Move(Axis::X),
    Handle::Move(Axis::Y),
    Handle::Move(Axis::Z),
];
const TURN: [Handle; 3] = [
    Handle::Turn(Axis::X),
    Handle::Turn(Axis::Y),
    Handle::Turn(Axis::Z),
];

/// A camera at `from` the anchor that looks at it.
fn eye(from: DVec3) -> Eye {
    let to = -from.normalize();
    Eye {
        camera: Camera {
            eye: ANCHOR + from,
            yaw: to.x.atan2(to.y),
            pitch: to.z.asin(),
            ..Camera::default()
        },
        rect: Rect::from_min_size(pos2(40.0, 30.0), vec2(1000.0, 700.0)),
    }
}

/// From the south-west and above, 60 m away.
fn slanted() -> Eye {
    eye(DVec3::new(-30.0, -40.0, 33.0))
}

fn gizmo(handles: &[Handle]) -> Gizmo {
    Gizmo {
        anchor: ANCHOR,
        axes: WORLD_AXES,
        handles: handles.to_vec(),
    }
}

/// Grabs `gizmo` at `from` and drags to each of `to`; what the last one asks for.
fn drag(eye: &Eye, gizmo: &Gizmo, from: Pos2, to: &[Pos2]) -> Pull {
    let handle = gizmo.pick(eye, from).expect("a handle under the pointer");
    let mut grip = Grip::on(eye, gizmo, handle, from).expect("it can be held");
    to.iter()
        .filter_map(|pos| grip.pull(eye, *pos))
        .last()
        .expect("a result")
}

fn screen(eye: &Eye, at: DVec3) -> Pos2 {
    eye.screen(at).expect("in front of the camera")
}

#[test]
fn the_gizmo_has_one_size_on_the_screen() {
    for metres in [5.0, 60.0, 3000.0] {
        // the arrow to the east is seen at a right angle from the south
        let eye = eye(DVec3::new(0.0, -metres, 0.0));
        let g = gizmo(&MOVE);
        let tip = g.tip(&eye, Handle::Move(Axis::X)).expect("on the screen");
        let length = (tip - screen(&eye, ANCHOR)).length();
        assert!((length - SIZE_PT).abs() < 0.5, "{length} at {metres} m");
    }
}

#[test]
fn a_handle_is_picked_within_eight_points() {
    let eye = slanted();
    let g = gizmo(&MOVE);
    for handle in MOVE {
        let (tip, zero) = (g.tip(&eye, handle).unwrap(), screen(&eye, ANCHOR));
        let middle = zero + (tip - zero) * 0.7;
        let across = (tip - zero).normalized().rot90();
        assert_eq!(
            g.pick(&eye, middle + across * (GRAB_PT - 0.5)),
            Some(handle)
        );
        assert_eq!(g.pick(&eye, middle + across * (GRAB_PT + 0.5)), None);
    }
    // the middle belongs to the object, not to an arrow
    assert_eq!(g.pick(&eye, screen(&eye, ANCHOR)), None);
    // each ring at a point of it that is on no other one
    let g = gizmo(&TURN);
    let radius = eye.metres_per_point(ANCHOR).unwrap() * f64::from(SIZE_PT);
    for (axis, on) in [
        (Axis::X, DVec3::new(0.0, 0.6, 0.8)),
        (Axis::Y, DVec3::new(0.6, 0.0, 0.8)),
        (Axis::Z, DVec3::new(0.6, 0.8, 0.0)),
    ] {
        let pos = screen(&eye, ANCHOR + on * radius);
        assert_eq!(g.pick(&eye, pos), Some(Handle::Turn(axis)));
    }
}

/// The middles of the discs with the letters, in the order in which the handles are drawn.
fn letters(eye: &Eye, gizmo: &Gizmo) -> Vec<Pos2> {
    let discs = shapes(gizmo, eye, None, false);
    let discs = discs.iter().filter_map(|shape| match shape {
        Shape::Circle(disc) if disc.radius > 8.0 => Some(disc.center),
        _ => None,
    });
    discs.collect()
}

#[test]
fn a_letter_is_part_of_its_handle() {
    for step in 0..36 {
        let (sin, cos) = (f64::from(step) * 10.0 + 3.0).to_radians().sin_cos();
        let e = eye(DVec3::new(50.0 * sin, -50.0 * cos, 30.0));
        for handles in [MOVE, TURN] {
            let g = gizmo(&handles);
            let letters = letters(&e, &g);
            assert_eq!(letters.len(), 3);
            for (at, handle) in letters.into_iter().zip(handles) {
                for off in [vec2(0.0, 0.0), vec2(5.5, 5.5), vec2(-8.0, 0.0)] {
                    assert_eq!(g.pick(&e, at + off), Some(handle), "{off:?} at {step}");
                }
            }
        }
    }
    // beyond the letter it is no more
    let (e, g) = (slanted(), gizmo(&MOVE));
    let up = letters(&e, &g)[2];
    assert_eq!(g.pick(&e, up - vec2(0.0, 9.5)), None);
    // and pulled by its letter an arrow moves as by its line
    let by = vec2(0.0, -40.0);
    let (letter, line) = (up, up + vec2(0.0, 40.0));
    let pulls = [letter, line].map(|from| match drag(&e, &g, from, &[from + by]) {
        Pull::Lift(metres) => metres,
        other => panic!("{other:?}"),
    });
    assert!((pulls[0] - pulls[1]).abs() < 0.1 * pulls[1], "{pulls:?}");
}

#[test]
fn there_is_no_gizmo_behind_the_camera_or_outside_the_view() {
    let mut e = slanted();
    assert!(gizmo(&MOVE).is_seen(&e));
    e.camera.yaw += 60.0_f64.to_radians();
    assert!(!gizmo(&MOVE).is_seen(&e), "beside the view");
    e.camera.yaw += 120.0_f64.to_radians();
    assert!(!gizmo(&MOVE).is_seen(&e), "behind the camera");
    assert_eq!(gizmo(&MOVE).pick(&e, e.rect.center()), None);
}

#[test]
fn the_letter_of_a_ring_is_clear_of_the_other_rings() {
    // from all round: no line runs through the disc of a letter
    let g = gizmo(&TURN);
    for step in 0..36 {
        let (sin, cos) = (f64::from(step) * 10.0).to_radians().sin_cos();
        let e = eye(DVec3::new(50.0 * sin, -50.0 * cos, 30.0));
        for handle in TURN {
            let clear = |at: Pos2| {
                let others = TURN.into_iter().filter(|other| *other != handle);
                let lines = others.flat_map(|other| g.line(&e, other).unwrap());
                lines
                    .map(|on| (on - at).length())
                    .min_by(f32::total_cmp)
                    .unwrap()
            };
            let tip = g.letter(&e, handle).unwrap();
            assert!(clear(tip) > 12.0, "{handle:?} at {step}: {}", clear(tip));
        }
    }
}

#[test]
fn an_axis_that_points_at_the_eye_has_no_handle() {
    let towards = |deg: f64| {
        let (sin, cos) = deg.to_radians().sin_cos();
        eye(DVec3::new(60.0 * sin, -60.0 * cos, 0.0))
    };
    let g = gizmo(&MOVE);
    assert_eq!(g.tip(&towards(9.0), Handle::Move(Axis::Y)), None);
    assert!(g.tip(&towards(11.0), Handle::Move(Axis::Y)).is_some());
    let line = screen(&towards(9.0), ANCHOR + DVec3::new(0.0, -8.0, 0.0));
    assert_eq!(g.pick(&towards(9.0), line), None, "nor can it be grabbed");
}

#[test]
fn the_point_of_the_arrow_under_the_pointer_stays_under_it() {
    let eye = slanted();
    let g = gizmo(&MOVE);
    for (axis, k) in [Axis::X, Axis::Y, Axis::Z].into_iter().zip(WORLD_AXES) {
        let zero = screen(&eye, ANCHOR);
        let tip = g.tip(&eye, Handle::Move(axis)).unwrap();
        // grabbed where the pointer happens to be, not at the tip
        let from = zero + (tip - zero) * 0.6;
        let radius = eye.metres_per_point(ANCHOR).unwrap() * f64::from(SIZE_PT);
        let grabbed = (1..100)
            .map(|i| f64::from(i) / 100.0 * radius)
            .min_by(|a, b| {
                let off = |s: f64| (screen(&eye, ANCHOR + k * s) - from).length();
                off(*a).total_cmp(&off(*b))
            })
            .unwrap();
        let to = screen(&eye, ANCHOR + k * (grabbed + 12.5));
        let got = drag(&eye, &g, from, &[to]);
        let moved = match got {
            Pull::Level(d) => DVec3::new(d.x, d.y, 0.0),
            Pull::Lift(m) => DVec3::new(0.0, 0.0, m),
            other => panic!("{other:?}"),
        };
        assert!((moved - k * 12.5).length() < 0.2, "{axis:?}: {got:?}");
        // along this axis only, not nearly
        let beside = [moved.x, moved.y, moved.z]
            .into_iter()
            .zip(k.to_array())
            .filter(|&(_, along)| along.abs() < 0.5)
            .all(|(v, _)| v.abs() < 1e-12);
        assert!(beside, "{axis:?}: {got:?}");
    }
}

#[test]
fn local_arrows_follow_the_yaw_and_stay_level() {
    let turn = Turn {
        yaw_deg: 30.0,
        pitch_deg: 40.0,
        roll_deg: 50.0,
    };
    let [x, y, z] = level_axes(turn.yaw_deg);
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    assert!((x - DVec3::new(cos, -sin, 0.0)).length() < 1e-12, "{x}");
    assert!((y - DVec3::new(sin, cos, 0.0)).length() < 1e-12, "{y}");
    assert_eq!(z, DVec3::Z);
}

#[test]
fn an_arrow_keeps_the_last_place_when_the_pointer_leaves_the_world() {
    // the arrow to the north runs to the horizon: above that the pointer is nowhere on it
    let eye = eye(DVec3::new(-8.0, -40.0, 10.0));
    let g = gizmo(&[Handle::Move(Axis::Y)]);
    let (zero, tip) = (
        screen(&eye, ANCHOR),
        g.tip(&eye, Handle::Move(Axis::Y)).unwrap(),
    );
    let from = zero + (tip - zero) * 0.6;
    let mut grip = Grip::on(&eye, &g, Handle::Move(Axis::Y), from).unwrap();
    let good = grip.pull(&eye, from + (tip - zero) * 0.3).unwrap();
    // far past the point where all lines to the north meet
    let sky = screen(&eye, ANCHOR + DVec3::Y * 1e7) + vec2(0.0, -200.0);
    let sky = sky + (tip - zero).normalized() * 3000.0;
    let after = grip.pull(&eye, sky).unwrap();
    let Pull::Level(d) = after else {
        panic!("{after:?}")
    };
    assert!(d.y.is_finite());
    assert_eq!(after, good, "it stays where it was");
    assert_eq!(grip.pull(&eye, pos2(f32::NAN, 0.0)), Some(good));
}

#[test]
fn a_ring_turns_by_the_angle_in_its_plane() {
    // from above, and from below on the other side, where every ring is seen from its back
    for from in [(-30.0, -40.0, 33.0), (28.0, 41.0, -35.0)] {
        a_ring_turns_seen_from(&eye(DVec3::from(from)));
    }
}

fn a_ring_turns_seen_from(eye: &Eye) {
    let g = gizmo(&TURN);
    let radius = eye.metres_per_point(ANCHOR).unwrap() * f64::from(SIZE_PT);
    // counter-clockwise seen from the tip of the axis
    let [x, y, z] = WORLD_AXES;
    for (axis, k, u, v) in [(Axis::X, x, y, z), (Axis::Y, y, z, x), (Axis::Z, z, x, y)] {
        let on = |deg: f64| {
            let (sin, cos) = deg.to_radians().sin_cos();
            screen(eye, ANCHOR + (u * cos + v * sin) * radius)
        };
        let mut grip = Grip::on(eye, &g, Handle::Turn(axis), on(20.0)).unwrap();
        for turned in [10.0, 75.0, 170.0, -100.0] {
            let Some(Pull::Around { axis, deg }) = grip.pull(eye, on(20.0 + turned)) else {
                panic!("no turn")
            };
            assert_eq!(axis, k);
            assert!((deg - turned).abs() < 0.05, "{deg} is not {turned}");
        }
    }
}

#[test]
fn a_ring_seen_from_its_edge_turns_along_its_tangent() {
    // level with the anchor: the ring around Z is a line across the screen
    let eye = eye(DVec3::new(0.0, -60.0, 0.0));
    let g = gizmo(&[Handle::Turn(Axis::Z)]);
    let from = screen(&eye, ANCHOR) + vec2(20.0, 3.0);
    // its near side goes to the east when it turns counter-clockwise: the length of the arm is one radian
    let got = drag(&eye, &g, from, &[from + vec2(SIZE_PT, 5.0)]);
    let Pull::Around { axis, deg } = got else {
        panic!("{got:?}")
    };
    assert_eq!(axis, DVec3::Z);
    assert!((deg - 1.0_f64.to_degrees()).abs() < 1.0, "{deg}");
}

#[test]
fn scale_is_the_ratio_of_the_distances_on_the_screen() {
    let eye = slanted();
    let g = gizmo(&[Handle::Scale]);
    let zero = screen(&eye, ANCHOR);
    let tip = g.tip(&eye, Handle::Scale).unwrap();
    let ratio = |to: Pos2| match drag(&eye, &g, tip, &[to]) {
        Pull::Times(ratio) => ratio,
        other => panic!("{other:?}"),
    };
    assert!((ratio(zero + (tip - zero) * 2.0) - 2.0).abs() < 1e-3);
    assert!((ratio(zero + (tip - zero) * 0.5) - 0.5).abs() < 1e-3);
    assert!(ratio(zero) > 0.0, "never nothing");
}

#[test]
fn the_body_moves_in_the_level_plane_of_the_grabbed_point() {
    let eye = slanted();
    // the top of a tower, 20 m over the anchor
    let top = ANCHOR + DVec3::new(1.0, 2.0, 20.0);
    let mut grip = Grip::body(&eye, screen(&eye, top), top).unwrap();
    let to = top + DVec3::new(-7.0, 11.0, 0.0);
    let Some(Pull::Level(d)) = grip.pull(&eye, screen(&eye, to)) else {
        panic!("no move")
    };
    assert!((d.x + 7.0).abs() < 0.01 && (d.y - 11.0).abs() < 0.01, "{d}");
    // above the horizon of that plane: the last place stays
    let above = screen(&eye, ANCHOR + DVec3::new(6000.0, 8000.0, 0.0)) - vec2(0.0, 400.0);
    assert_eq!(grip.pull(&eye, above), Some(Pull::Level(d)));
}

/// What a drag of the body asks for: grabbed at the anchor, which is seen `deg` degrees up from 10 m away, and pulled by
/// `by` points on the screen.
fn body_from(deg: f64, by: Vec2) -> DVec2 {
    let (sin, cos) = deg.to_radians().sin_cos();
    let eye = eye(DVec3::new(-6.0 * cos, -8.0 * cos, -10.0 * sin));
    let from = screen(&eye, ANCHOR);
    let mut grip = Grip::body(&eye, from, ANCHOR).expect("it can be held");
    match grip.pull(&eye, from + by) {
        Some(Pull::Level(by)) => by,
        other => panic!("{deg} degrees: {other:?}"),
    }
}

#[test]
fn the_body_does_not_run_away_near_eye_level() {
    // the way from the eye to the anchor, and to the right of it
    let (ahead, right) = (DVec2::new(0.6, 0.8), DVec2::new(0.8, -0.6));
    for deg in [-9.0, -3.0, -0.3, 0.0, 0.3, 3.0, 9.0] {
        for up in [-3.0, 3.0] {
            let moved = body_from(deg, vec2(0.0, -up));
            let far = moved.dot(ahead);
            assert!(
                (0.02..0.5).contains(&far.abs()),
                "{up} points at {deg} degrees: {moved}"
            );
            // up on the screen is further away on what is seen from above, and nearer on what is seen from below
            assert_eq!(far > 0.0, (up > 0.0) == (deg <= 0.0), "{deg}: {moved}");
        }
        // to the side it stays under the pointer: 10 m away a point is 1.65 cm here
        let moved = body_from(deg, vec2(20.0, 0.0));
        assert!((moved.dot(right) - 0.33).abs() < 0.02, "{deg}: {moved}");
        assert!(moved.dot(ahead).abs() < 0.05, "{deg}: {moved}");
    }
}

#[test]
fn the_rule_for_eye_level_begins_without_a_jump() {
    for side in [-1.0, 1.0] {
        for by in [vec2(0.0, -30.0), vec2(0.0, 30.0), vec2(50.0, 20.0)] {
            let (flat, level) = (body_from(side * 9.999, by), body_from(side * 10.001, by));
            assert!((flat - level).length() < 0.01, "{by:?}: {flat} {level}");
        }
    }
}

/// The largest difference of two sets of axes.
fn apart(a: [DVec3; 3], b: [DVec3; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).length())
        .fold(0.0, f64::max)
}

#[test]
fn the_axes_of_a_model_are_those_of_the_world_file() {
    let turn = Turn {
        yaw_deg: 35.0,
        pitch_deg: -20.0,
        roll_deg: 70.0,
    };
    let object = PlacedObject {
        id: None,
        model: String::new(),
        x: 0.0,
        y: 0.0,
        yaw: turn.yaw_deg.to_radians(),
        scale: 1.0,
    };
    let free = Orientation::Free {
        pitch_rad: turn.pitch_deg.to_radians(),
        roll_rad: turn.roll_deg.to_radians(),
    };
    let [right, up, forward, _] = object_matrix(&object_transform(&object, 0.0, free, None))
        .map(|[x, y, z, _]| DVec3::new(f64::from(x), f64::from(y), f64::from(z)));
    assert!(apart(axes_of(turn), [right, forward, up]) < 1e-9);
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig {
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x6769_7a6d),
        ..proptest::prelude::ProptestConfig::default()
    })]

    /// A turn about any axis, applied to any orientation and taken apart again, is that turn: also straight up and
    /// down, where yaw and roll are about the same axis.
    #[test]
    fn a_turn_taken_apart_is_the_same_turn(
        yaw in 0.0..360.0_f64,
        pitch in proptest::prop_oneof![
            -180.0..180.0_f64,
            89.9..90.1_f64,
            -90.0001..-89.9999_f64,
            proptest::prelude::Just(90.0),
            proptest::prelude::Just(-90.0),
        ],
        roll in -180.0..180.0_f64,
        axis in 0_usize..6,
        deg in -180.0..180.0_f64,
    ) {
        let start = Turn { yaw_deg: yaw, pitch_deg: pitch, roll_deg: roll };
        let own = axes_of(start);
        let k = WORLD_AXES.iter().chain(&own).nth(axis).copied().unwrap();
        let turned = start.around(k, deg);
        let (sin, cos) = deg.to_radians().sin_cos();
        let want = own.map(|v| v * cos + k.cross(v) * sin + k * k.dot(v) * (1.0 - cos));
        // to the hundredth of a degree the file holds, in each of the three
        proptest::prop_assert!(apart(axes_of(turned), want) < 5e-4, "{turned:?}");
        proptest::prop_assert!((0.0..360.0).contains(&turned.yaw_deg));
        for v in [turned.pitch_deg, turned.roll_deg] {
            proptest::prop_assert!((-180.0..=180.0).contains(&v));
        }
        for v in [turned.yaw_deg, turned.pitch_deg, turned.roll_deg] {
            // the very number that "123.45" in the file is, and no negative zero
            let written: f64 = format!("{v:.2}").parse().unwrap();
            proptest::prop_assert!(v.to_bits() == (written + 0.0).to_bits(), "{v}");
        }
    }
}

#[test]
fn the_vertical_axis_turns_only_the_yaw() {
    let start = Turn {
        yaw_deg: 10.0,
        pitch_deg: 33.33,
        roll_deg: -120.0,
    };
    // counter-clockwise is to the left, which is less yaw; the value is a whole degree, as on the map
    let turned = start.dragged(DVec3::Z, 25.3);
    assert_eq!(
        turned,
        Turn {
            yaw_deg: 345.0,
            ..start
        }
    );
    // the same for the own axis of a model that stands upright
    let upright = Turn {
        yaw_deg: 12.3,
        pitch_deg: 0.0,
        roll_deg: 0.0,
    };
    let [.., up] = axes_of(upright);
    assert_eq!(upright.dragged(up, -5.0), upright.dragged(DVec3::Z, -5.0));
    assert!((upright.dragged(up, -5.0).yaw_deg - 17.0).abs() < 1e-9);
}

#[test]
fn a_turn_about_a_level_axis_snaps_to_whole_degrees() {
    let start = Turn::default();
    // nose up is counter-clockwise about the axis to the right
    let turned = start.dragged(DVec3::X, 30.4);
    assert_eq!(
        turned,
        Turn {
            pitch_deg: 30.0,
            ..start
        }
    );
    // right side down is clockwise about the axis forward, as seen from its tip
    let turned = start.dragged(DVec3::Y, 9.6);
    assert_eq!(
        turned,
        Turn {
            roll_deg: 10.0,
            ..start
        }
    );
    let odd = Turn {
        yaw_deg: 12.34,
        pitch_deg: 5.67,
        roll_deg: 8.9,
    };
    assert_eq!(odd.dragged(DVec3::X, 0.4), odd, "no turn changes nothing");
}

#[test]
fn the_axes_differ_in_lightness() {
    let [x, y, z] = [colours::X, colours::Y, colours::Z].map(lightness);
    for (a, b) in [(x, y), (y, z), (z, x)] {
        assert!((a - b).abs() >= 20.0, "{x:.0} {y:.0} {z:.0}");
    }
    for (name, l) in [("x", x), ("y", y), ("z", z)] {
        let apart = l - lightness(colours::EDGE);
        assert!(apart >= 25.0, "{name} is {apart:.0} from its edge");
    }
}

/// How often `colour` is the colour of a line or an area of `shapes`, and the widest line of it.
fn used(shapes: &[Shape], colour: eframe::egui::Color32) -> (usize, f32) {
    let mut found = (0, 0.0_f32);
    let mut line = |stroke: eframe::egui::Stroke| {
        if stroke.color == colour {
            found = (found.0 + 1, found.1.max(stroke.width));
        }
    };
    for shape in shapes {
        match shape {
            Shape::LineSegment { stroke, .. } => line(*stroke),
            Shape::Path(path) => {
                if let eframe::egui::epaint::ColorMode::Solid(c) = path.stroke.color {
                    line(eframe::egui::Stroke::new(path.stroke.width, c));
                }
            }
            _ => {}
        }
    }
    found
}

#[test]
fn only_the_handles_there_are_get_drawn_and_the_marked_one_stands_out() {
    let eye = slanted();
    let all = shapes(&gizmo(&MOVE), &eye, None, false);
    for colour in [colours::X, colours::Y, colours::Z] {
        assert!(used(&all, colour).0 > 0);
    }
    let flat = shapes(&gizmo(&MOVE[..2]), &eye, None, false);
    assert_eq!(used(&flat, colours::Z).0, 0, "no arrow up");
    assert_eq!(used(&all, colours::MARK).0, 0);
    let marked = shapes(&gizmo(&MOVE), &eye, Some(Handle::Move(Axis::Y)), false);
    assert!(used(&marked, colours::MARK).0 > 0);
    assert!(used(&marked, colours::Y).1 > used(&all, colours::Y).1);
    assert!((used(&marked, colours::X).1 - used(&all, colours::X).1).abs() < 1e-6);
    // while one is held the others step back
    let held = shapes(&gizmo(&MOVE), &eye, Some(Handle::Move(Axis::Y)), true);
    assert!(used(&held, colours::Y).0 > 0);
    assert_eq!(used(&held, colours::X).0, 0, "not in its full colour");
}

#[test]
fn nothing_is_drawn_of_a_gizmo_that_is_not_in_the_view() {
    let mut eye = slanted();
    assert_ne!(shapes(&gizmo(&TURN), &eye, None, false), []);
    eye.camera.yaw += 180.0_f64.to_radians();
    assert_eq!(shapes(&gizmo(&TURN), &eye, None, false), []);
}
