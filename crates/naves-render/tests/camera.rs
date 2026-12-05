// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Behaviour of the Workbench-style camera on a flat and on a sloped fake ground.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use glam::{DVec2, DVec3};
use naves_render::{Camera, CameraInput, Ground, Ray, ViewPreset};

/// The camera keeps the eye at least this many metres above the ground; `MIN_CLEARANCE` in the camera is private.
const MIN_CLEARANCE_M: f64 = 1.5;

/// Flat ground at a fixed height.
struct Flat(f64);

impl Ground for Flat {
    fn height(&self, _x: f64, _y: f64) -> f64 {
        self.0
    }
    fn pick(&self, ray: &Ray) -> Option<DVec3> {
        if ray.dir.z >= 0.0 {
            return None;
        }
        let t = (self.0 - ray.origin.z) / ray.dir.z;
        (t > 0.0).then(|| ray.origin + ray.dir * t)
    }
}

/// Ground that rises 0.3 m per metre towards the east: z = 0.3 x.
struct Slope;

impl Ground for Slope {
    fn height(&self, x: f64, _y: f64) -> f64 {
        0.3 * x
    }
    fn pick(&self, ray: &Ray) -> Option<DVec3> {
        // Bisection on the signed height above the ground along the ray.
        let above = |t: f64| {
            let p = ray.origin + ray.dir * t;
            p.z - self.height(p.x, p.y)
        };
        if above(0.0) < 0.0 {
            return None;
        }
        let (mut lo, mut hi) = (0.0, 1.0e6);
        if above(hi) > 0.0 {
            return None;
        }
        for _ in 0..200 {
            let mid = f64::midpoint(lo, hi);
            if above(mid) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(ray.origin + ray.dir * lo)
    }
}

fn camera_at(eye: DVec3, yaw_deg: f64, pitch_deg: f64) -> Camera {
    Camera {
        eye,
        yaw: yaw_deg.to_radians(),
        pitch: pitch_deg.to_radians(),
        ..Camera::default()
    }
}

#[test]
fn look_turns_in_place() {
    let mut cam = camera_at(DVec3::new(10.0, 20.0, 300.0), 0.0, -20.0);
    let eye = cam.eye;
    cam.apply(CameraInput::Look { dx: 100.0, dy: 0.0 }, &Flat(0.0));
    assert_eq!(cam.eye, eye);
    assert!(
        (cam.yaw.to_degrees() - 15.0).abs() < 1e-9,
        "{}",
        cam.yaw.to_degrees()
    );
}

#[test]
fn look_clamps_the_pitch() {
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 300.0), 0.0, 0.0);
    cam.apply(
        CameraInput::Look {
            dx: 0.0,
            dy: 100_000.0,
        },
        &Flat(0.0),
    );
    assert!((cam.pitch.to_degrees() + 89.0).abs() < 1e-9);
    cam.apply(
        CameraInput::Look {
            dx: 0.0,
            dy: -1_000_000.0,
        },
        &Flat(0.0),
    );
    assert!((cam.pitch.to_degrees() - 89.0).abs() < 1e-9);
}

#[test]
fn pan_moves_in_the_camera_plane() {
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 300.0), 30.0, -25.0);
    let (eye, dir) = (cam.eye, cam.direction());
    cam.apply(
        CameraInput::Pan {
            dx: 40.0,
            dy: -70.0,
        },
        &Flat(0.0),
    );
    let moved = cam.eye - eye;
    assert!(moved.length() > 1.0);
    assert!(
        moved.dot(dir).abs() < 1e-9,
        "left the camera plane: {}",
        moved.dot(dir)
    );
    // Dragging right moves the camera left, in screen terms.
    assert!(moved.dot(cam.right()) < 0.0);
}

#[test]
fn orbit_keeps_the_distance_to_the_pivot() {
    let pivot = DVec3::new(100.0, 200.0, 0.0);
    let mut cam = camera_at(DVec3::new(100.0, -300.0, 400.0), 0.0, -40.0);
    let before = (cam.eye - pivot).length();
    for i in 0..10 {
        cam.apply(
            CameraInput::Orbit {
                pivot,
                dx: 37.0,
                dy: f64::from(i) * 3.0 - 10.0,
            },
            &Flat(-1000.0),
        );
    }
    assert!(((cam.eye - pivot).length() - before).abs() < 1e-6);
    // The pivot stays in the middle of the view.
    let to_pivot = (pivot - cam.eye).normalize();
    assert!(to_pivot.dot(cam.direction()) > 1.0 - 1e-9);
}

#[test]
fn the_wheel_moves_towards_the_point() {
    let target = DVec3::new(0.0, 500.0, 0.0);
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 300.0), 0.0, -30.0);
    let before = (target - cam.eye).length();
    cam.apply(
        CameraInput::Dolly {
            towards: target,
            steps: 1.0,
        },
        &Flat(0.0),
    );
    let after = (target - cam.eye).length();
    assert!((after - before * 0.85).abs() < 1e-9, "{before} -> {after}");
    cam.apply(
        CameraInput::Dolly {
            towards: target,
            steps: -1.0,
        },
        &Flat(0.0),
    );
    assert!(((target - cam.eye).length() - before).abs() < 1e-9);
}

#[test]
fn the_wheel_stops_two_metres_from_the_point() {
    let target = DVec3::new(0.0, 100.0, 50.0);
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 60.0), 0.0, 0.0);
    for _ in 0..200 {
        cam.apply(
            CameraInput::Dolly {
                towards: target,
                steps: 3.0,
            },
            &Flat(0.0),
        );
    }
    assert!(((target - cam.eye).length() - 2.0).abs() < 1e-9);
}

#[test]
fn fly_speed_scales_with_the_height_above_ground() {
    let flown = |height: f64| {
        let mut cam = camera_at(DVec3::new(0.0, 0.0, height), 0.0, 0.0);
        let eye = cam.eye;
        cam.apply(
            CameraInput::Fly {
                forward: 1.0,
                right: 0.0,
                up: 0.0,
                dt: 0.5,
                speed: 1.0,
            },
            &Flat(0.0),
        );
        (cam.eye - eye).length()
    };
    let ratio = flown(200.0) / flown(20.0);
    assert!((ratio - 10.0).abs() < 1e-9, "{ratio}");
    // Close to the ground the speed has a floor.
    let low = flown(2.0);
    assert!((low - 0.5 * 10.0).abs() < 1e-9, "{low}");
}

#[test]
fn the_camera_never_goes_under_the_ground() {
    let ground = Slope;
    // Fly down and uphill into the slope.
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 50.0), 90.0, -60.0);
    for _ in 0..200 {
        cam.apply(
            CameraInput::Fly {
                forward: 1.0,
                right: 0.0,
                up: -0.5,
                dt: 0.1,
                speed: 3.0,
            },
            &ground,
        );
        assert!(cam.eye.z >= ground.height(cam.eye.x, cam.eye.y) + 1.5 - 1e-9);
    }
    // Orbit round a pivot on the slope from above to below its tangent plane.
    let pivot = DVec3::new(100.0, 0.0, ground.height(100.0, 0.0));
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 200.0), 90.0, -40.0);
    for _ in 0..100 {
        cam.apply(
            CameraInput::Orbit {
                pivot,
                dx: 25.0,
                dy: -15.0,
            },
            &ground,
        );
        assert!(cam.eye.z >= ground.height(cam.eye.x, cam.eye.y) + 1.5 - 1e-9);
    }
    // Pan and dolly too.
    for _ in 0..50 {
        cam.apply(CameraInput::Pan { dx: 30.0, dy: 80.0 }, &ground);
        assert!(cam.eye.z >= ground.height(cam.eye.x, cam.eye.y) + 1.5 - 1e-9);
    }
}

#[test]
fn nonsense_input_changes_nothing() {
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 300.0), 10.0, -10.0);
    let before = cam;
    cam.apply(
        CameraInput::Look {
            dx: f64::NAN,
            dy: 0.0,
        },
        &Flat(0.0),
    );
    cam.apply(
        CameraInput::Pan {
            dx: f64::INFINITY,
            dy: 0.0,
        },
        &Flat(0.0),
    );
    cam.apply(
        CameraInput::Fly {
            forward: f64::NAN,
            right: 0.0,
            up: 0.0,
            dt: 1.0,
            speed: 1.0,
        },
        &Flat(0.0),
    );
    assert_eq!(cam, before);
}

#[test]
fn focus_round_trips() {
    for ground in [&Flat(120.0) as &dyn Ground, &Slope] {
        let centre = (400.0, 900.0);
        let cam = Camera::from_focus(centre, 2000.0, ground);
        let (c, span) = cam.focus(ground);
        assert!(
            (c.0 - centre.0).abs() < 0.5 && (c.1 - centre.1).abs() < 0.5,
            "{c:?}"
        );
        assert!((span / 2000.0 - 1.0).abs() < 0.01, "{span}");
    }
}

#[test]
fn from_focus_looks_north_from_the_south_at_45_degrees() {
    let cam = Camera::from_focus((0.0, 0.0), 1000.0, &Flat(0.0));
    assert!(cam.yaw.abs() < 1e-12);
    assert!((cam.pitch.to_degrees() + 45.0).abs() < 1e-9);
    assert!(cam.eye.y < 0.0 && cam.eye.z > 0.0);
}

#[test]
fn a_ray_through_the_centre_points_where_the_camera_looks() {
    let cam = camera_at(DVec3::new(5.0, 6.0, 700.0), 33.0, -41.0);
    let ray = cam.ray(DVec2::ZERO, 16.0 / 9.0);
    assert_eq!(ray.origin, cam.eye);
    assert!(ray.dir.dot(cam.direction()) > 1.0 - 1e-12);
    assert!((ray.dir.length() - 1.0).abs() < 1e-12);
    // The top edge is fov/2 above the centre.
    let top = cam.ray(DVec2::new(0.0, 1.0), 1.0);
    let angle = top.dir.dot(cam.direction()).acos();
    assert!((angle - cam.fov_y / 2.0).abs() < 1e-9);
}

#[test]
fn view_proj_uses_reverse_z_relative_to_the_eye() {
    let cam = camera_at(DVec3::new(1.0e6, 2.0e6, 500.0), 0.0, 0.0);
    let m = cam.view_proj(1.0, 1.0, 10_000.0);
    // World points are given relative to the eye (precision on large maps).
    let project = |rel: glam::Vec3| {
        let p = m * rel.extend(1.0);
        p.z / p.w
    };
    let near = project(glam::Vec3::new(0.0, 1.0, 0.0));
    let far = project(glam::Vec3::new(0.0, 10_000.0, 0.0));
    assert!((near - 1.0).abs() < 1e-5, "{near}");
    assert!(far.abs() < 1e-5, "{far}");
}

#[test]
fn frame_fits_the_box_and_keeps_the_direction() {
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 10.0), 20.0, -35.0);
    let (yaw, pitch) = (cam.yaw, cam.pitch);
    let (lo, hi) = (DVec3::new(0.0, 0.0, 0.0), DVec3::new(100.0, 100.0, 20.0));
    cam.frame((lo, hi));
    assert!((cam.yaw - yaw).abs() < 1e-12 && (cam.pitch - pitch).abs() < 1e-12);
    let centre = (lo + hi) / 2.0;
    assert!((centre - cam.eye).normalize().dot(cam.direction()) > 1.0 - 1e-9);
    let radius = (hi - lo).length() / 2.0;
    assert!((centre - cam.eye).length() * (cam.fov_y / 2.0).sin() >= radius - 1e-9);
}

#[test]
fn the_focus_of_a_camera_that_looks_at_the_sky_is_on_the_ground_ahead() {
    let ground = Flat(0.0);
    let cam = camera_at(DVec3::new(0.0, 0.0, 50.0), 0.0, 30.0);
    let ((x, y), span) = cam.focus(&ground);
    assert!(x.abs() < 1e-6, "straight ahead, not sideways: {x}");
    assert!(y >= 49.0, "100 m or the height ahead of the eye: {y}");
    assert!(span > 0.0);
}

#[test]
fn a_dolly_towards_the_eye_itself_changes_nothing() {
    let ground = Flat(0.0);
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 50.0), 0.0, -45.0);
    let before = cam.eye;
    cam.apply(
        CameraInput::Dolly {
            towards: before,
            steps: 1.0,
        },
        &ground,
    );
    assert_eq!(cam.eye, before);
}

#[test]
fn framing_a_box_that_is_not_a_number_changes_nothing() {
    let mut cam = camera_at(DVec3::new(0.0, 0.0, 50.0), 0.0, -45.0);
    let before = cam.eye;
    cam.frame((DVec3::new(f64::NAN, 0.0, 0.0), DVec3::ONE));
    assert_eq!(cam.eye, before);
}

/// An 8192 m map with 1800 m of relief, the box the presets are tested with.
fn map_box() -> (DVec3, DVec3) {
    (DVec3::ZERO, DVec3::new(8192.0, 8192.0, 1800.0))
}

/// Every preset, so that a test can go through all five.
fn every_preset() -> [ViewPreset; 5] {
    [
        ViewPreset::Above,
        ViewPreset::North,
        ViewPreset::East,
        ViewPreset::South,
        ViewPreset::West,
    ]
}

#[test]
fn above_looks_straight_down_with_north_up() {
    let cam = Camera::preset(ViewPreset::Above, map_box(), &Flat(0.0));
    assert!(
        cam.pitch < -88.0_f64.to_radians(),
        "{}",
        cam.pitch.to_degrees()
    );
    // North up: no turn at all.
    assert!(cam.yaw.abs() < 1e-9, "{}", cam.yaw);
}

#[test]
fn side_presets_look_across_the_map() {
    let cases = [
        (ViewPreset::North, PI),
        (ViewPreset::East, -FRAC_PI_2),
        (ViewPreset::South, 0.0),
        (ViewPreset::West, FRAC_PI_2),
    ];
    for (preset, want) in cases {
        let cam = Camera::preset(preset, map_box(), &Flat(0.0));
        // Round the compass: -pi/2 and 3*pi/2 are the same heading.
        let off = (cam.yaw.rem_euclid(TAU) - want.rem_euclid(TAU)).abs();
        assert!(
            off.min(TAU - off) < 1e-9,
            "{preset:?}: {} is not {want}",
            cam.yaw
        );
        assert!(
            (cam.pitch + 35.0_f64.to_radians()).abs() < 1e-9,
            "{preset:?}: {}",
            cam.pitch.to_degrees()
        );
    }
}

#[test]
fn every_preset_shows_all_corners() {
    let (lo, hi) = map_box();
    for preset in every_preset() {
        let cam = Camera::preset(preset, (lo, hi), &Flat(0.0));
        let view_proj = cam.view_proj(1.0, 1.0, 1.0e6);
        for &x in &[lo.x, hi.x] {
            for &y in &[lo.y, hi.y] {
                for &z in &[lo.z, hi.z] {
                    let corner = DVec3::new(x, y, z);
                    // The matrix is relative to the eye; relative in f64, then narrowed to f32.
                    let clip = view_proj * (corner - cam.eye).as_vec3().extend(1.0);
                    assert!(clip.w > 0.0, "{preset:?}: {corner:?} is behind the eye");
                    let (ndc_x, ndc_y) = (clip.x / clip.w, clip.y / clip.w);
                    let inside = (-1.0..=1.0).contains(&ndc_x) && (-1.0..=1.0).contains(&ndc_y);
                    assert!(
                        inside,
                        "{preset:?}: {corner:?} is outside the view at {ndc_x} {ndc_y}"
                    );
                }
            }
        }
    }
}

#[test]
fn presets_stay_above_the_ground() {
    for preset in every_preset() {
        // a small box far below the ground: only the clearance can put the eye where it belongs
        let small = (DVec3::ZERO, DVec3::splat(10.0));
        let cam = Camera::preset(preset, small, &Flat(5000.0));
        assert!(
            cam.eye.z >= 5000.0 + MIN_CLEARANCE_M,
            "{preset:?}: {}",
            cam.eye.z
        );
    }
}

#[test]
fn a_box_with_nan_leaves_a_usable_camera() {
    let bounds = (
        DVec3::new(f64::NAN, 0.0, 0.0),
        DVec3::new(8192.0, 8192.0, 1800.0),
    );
    let cam = Camera::preset(ViewPreset::Above, bounds, &Flat(0.0));
    // `frame` skips a box that is not a number; the camera is still usable.
    assert!(cam.eye.is_finite(), "{:?}", cam.eye);
    assert!(cam.yaw.is_finite() && cam.pitch.is_finite());
}
